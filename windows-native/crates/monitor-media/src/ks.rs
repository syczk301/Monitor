//! UVC MJPEG pin, for cameras whose 4K mode is not exposed by the frame server.
//! All handles and outstanding reads belong to the recorder thread.
use anyhow::{Context, Result, ensure};
use std::{
    fs::{File, OpenOptions},
    mem::size_of,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_IO_PENDING, HANDLE},
        Media::KernelStreaming::*,
        System::{IO::*, Threading::CreateEventW},
    },
    core::{GUID, PCWSTR},
};

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
fn identifier(set: GUID, id: u32, flags: u32) -> KSIDENTIFIER {
    KSIDENTIFIER {
        Anonymous: KSIDENTIFIER_0 {
            Anonymous: KSIDENTIFIER_0_0 {
                Set: set,
                Id: id,
                Flags: flags,
            },
        },
    }
}

fn query(filter: HANDLE, id: u32, extra: &[u8]) -> Result<Vec<u8>> {
    let mut input = KSPROPSETID_Pin.to_u128().to_be_bytes().to_vec();
    // GUID fields use Windows in-memory byte order.
    input[0..4].reverse();
    input[4..6].reverse();
    input[6..8].reverse();
    for word in [id, KSPROPERTY_TYPE_GET, 0, 0] {
        input.extend(word.to_le_bytes());
    }
    input.extend(extra);
    let mut out = vec![0u8; 65536];
    let mut len = 0;
    unsafe {
        DeviceIoControl(
            filter,
            IOCTL_KS_PROPERTY,
            Some(input.as_ptr().cast()),
            input.len() as u32,
            Some(out.as_mut_ptr().cast()),
            out.len() as u32,
            Some(&mut len),
            None,
        )?;
    }
    out.truncate(len as usize);
    Ok(out)
}

fn word(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}
fn format_4k(b: &[u8]) -> bool {
    b.len() == 152
        && word(b, 0) == 152
        && &b[32..36] == b"MJPG"
        && word(b, 116) == 3840
        && word(b, 120) == 2160
        && (333_000..=334_000).contains(&i64::from_le_bytes(b[104..112].try_into().unwrap()))
}
fn negotiate(filter: HANDLE) -> Result<Vec<u8>> {
    let ranges = query(filter, KSPROPERTY_PIN_DATARANGES.0 as u32, &[])?;
    let mut b = ranges.get(8..).context("no video ranges")?;
    while b.len() >= 64 {
        let n = word(b, 0) as usize;
        ensure!(n >= 64 && n <= b.len(), "invalid driver range");
        // KS_DATARANGE_VIDEO with FORMAT_VideoInfo (not VideoInfo2).
        if n == 296 && &b[32..36] == b"MJPG" && word(b, 260) == 3840 && word(b, 264) == 2160 {
            let mut list = ((n + 8) as u32).to_le_bytes().to_vec();
            list.extend(1u32.to_le_bytes());
            list.extend(&b[..n]);
            let fmt = query(filter, KSPROPERTY_PIN_DATAINTERSECTION.0 as u32, &list)?;
            if format_4k(&fmt) {
                return Ok(fmt);
            }
        }
        b = b.get((n + 7) & !7..).unwrap_or_default();
    }
    anyhow::bail!("no native MJPEG 3840x2160 at 30 fps")
}
#[repr(C)]
struct Connect {
    pin: KSPIN_CONNECT,
    format: [u8; 152],
}
#[repr(C)]
#[derive(Default)]
struct Header {
    stream: KSSTREAM_HEADER,
    info: KS_FRAME_INFO,
}

struct Read {
    event: Handle,
    ov: Box<OVERLAPPED>,
    header: Box<Header>,
    data: Vec<u8>,
    pending: bool,
}
impl Read {
    fn new() -> Result<Self> {
        let event = Handle(unsafe { CreateEventW(None, true, false, PCWSTR::null())? });
        Ok(Self {
            event,
            ov: Box::default(),
            header: Box::default(),
            data: vec![0; 3840 * 2160 * 2],
            pending: false,
        })
    }
    fn submit(&mut self, pin: HANDLE) -> Result<()> {
        *self.ov = OVERLAPPED {
            hEvent: self.event.0,
            ..Default::default()
        };
        *self.header = Header::default();
        self.header.stream.Size = size_of::<Header>() as u32;
        self.header.stream.FrameExtent = self.data.len() as u32;
        self.header.stream.Data = self.data.as_mut_ptr().cast();
        self.header.info.ExtendedHeaderSize = size_of::<KS_FRAME_INFO>() as u32;
        // The driver holds these heap addresses until completion or cancellation.
        let r = unsafe {
            DeviceIoControl(
                pin,
                IOCTL_KS_READ_STREAM,
                None,
                0,
                Some((&raw mut *self.header).cast()),
                size_of::<Header>() as u32,
                None,
                Some(&mut *self.ov),
            )
        };
        if let Err(e) = r
            && e.code() != ERROR_IO_PENDING.to_hresult()
        {
            return Err(e.into());
        }
        self.pending = true;
        Ok(())
    }
}
pub(super) struct Camera {
    pin: Handle,
    _filter: File,
    reads: Vec<Read>,
    next: usize,
}
impl Camera {
    pub fn open(path: &str) -> Result<Self> {
        ensure!(
            path.to_ascii_lowercase().starts_with(r"\\?\usb#"),
            "not a USB source"
        );
        let filter = OpenOptions::new().access_mode(0).share_mode(3).open(path)?;
        let h = HANDLE(filter.as_raw_handle());
        let fmt = negotiate(h)?;
        let connect = Connect {
            pin: KSPIN_CONNECT {
                Interface: identifier(KSINTERFACESETID_Standard, 0, 0),
                Medium: identifier(KSMEDIUMSETID_Standard, 0, 0),
                Priority: KSPRIORITY {
                    PriorityClass: KSPRIORITY_NORMAL,
                    PrioritySubClass: 1,
                },
                ..Default::default()
            },
            format: fmt.try_into().unwrap(),
        };
        let mut pin = HANDLE::default();
        let code = unsafe { KsCreatePin(h, &connect.pin, 0x80000000, &mut pin) };
        ensure!(code == 0, "KsCreatePin returned {code}");
        let mut cam = Self {
            pin: Handle(pin),
            _filter: filter,
            reads: Vec::new(),
            next: 0,
        };
        for state in 1..=3 {
            cam.state(state)?;
        }
        for _ in 0..3 {
            cam.reads.push(Read::new()?);
            cam.reads.last_mut().unwrap().submit(pin)?;
        }
        Ok(cam)
    }
    fn state(&self, mut value: u32) -> Result<()> {
        let id = identifier(
            KSPROPSETID_Connection,
            KSPROPERTY_CONNECTION_STATE.0 as u32,
            KSPROPERTY_TYPE_SET,
        );
        let mut ov = OVERLAPPED::default();
        let mut bytes = 0;
        unsafe {
            if let Err(e) = DeviceIoControl(
                self.pin.0,
                IOCTL_KS_PROPERTY,
                Some((&raw const id).cast()),
                size_of::<KSIDENTIFIER>() as u32,
                Some((&raw mut value).cast()),
                4,
                Some(&mut bytes),
                Some(&mut ov),
            ) {
                if e.code() != ERROR_IO_PENDING.to_hresult() {
                    return Err(e.into());
                }
                GetOverlappedResult(self.pin.0, &ov, &mut bytes, true)?;
            }
        }
        Ok(())
    }
    pub fn next(&mut self) -> Result<Option<Vec<u8>>> {
        let slot = &mut self.reads[self.next];
        let mut bytes = 0;
        unsafe {
            GetOverlappedResultEx(self.pin.0, &*slot.ov, &mut bytes, 2200, false)?;
        }
        slot.pending = false;
        let n = slot.header.stream.DataUsed as usize;
        let data = slot.data.get(..n).context("invalid KS frame size")?;
        let frame = if data.starts_with(&[255, 216]) {
            data.windows(2)
                .rposition(|p| p == [255, 217])
                .map(|end| data[..end + 2].to_vec())
        } else {
            None
        };
        slot.submit(self.pin.0)?;
        self.next = (self.next + 1) % self.reads.len();
        Ok(frame)
    }
}
impl Drop for Camera {
    fn drop(&mut self) {
        for slot in &mut self.reads {
            if slot.pending {
                unsafe {
                    let _ = CancelIoEx(self.pin.0, Some(&*slot.ov));
                    let _ = GetOverlappedResult(self.pin.0, &*slot.ov, &mut 0, true);
                }
            }
        }
        for state in (0..=2).rev() {
            let _ = self.state(state);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn require_exact_uvc_mjpeg_format_and_rate() {
        let mut data = [0u8; 152];
        data[..4].copy_from_slice(&152u32.to_le_bytes());
        data[32..36].copy_from_slice(b"MJPG");
        data[116..120].copy_from_slice(&3840u32.to_le_bytes());
        data[120..124].copy_from_slice(&2160u32.to_le_bytes());
        data[104..112].copy_from_slice(&333333i64.to_le_bytes());
        assert!(format_4k(&data));
        assert!(!format_4k(&data[..128]));
        data[104..112].copy_from_slice(&666666i64.to_le_bytes());
        assert!(!format_4k(&data));
        data[104..112].copy_from_slice(&333333i64.to_le_bytes());
        data[116..120].copy_from_slice(&2560u32.to_le_bytes());
        assert!(!format_4k(&data));
    }
}
