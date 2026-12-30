use super::*;
use std::rc::Rc;

#[derive(Clone, Copy)]
pub(super) struct Zoom {
    scale: f32,
    // Offset as a fraction of the scaled image, independent of window size.
    offset: Point<f32>,
    drag: Option<Point<Pixels>>,
}
impl Default for Zoom {
    fn default() -> Self {
        Self {
            scale: 1.,
            offset: point(0., 0.),
            drag: None,
        }
    }
}
impl Zoom {
    fn change(&mut self, factor: f32, anchor: Point<f32>) {
        let next = (self.scale * factor).clamp(1., 10.);
        if next <= 1.0001 {
            *self = Self::default();
            return;
        }
        let delta = 1. / next - 1. / self.scale;
        self.offset.x += anchor.x * delta;
        self.offset.y += anchor.y * delta;
        self.scale = next;
    }
    fn constrain(&mut self, viewport: Size<Pixels>, fit: Size<Pixels>) {
        let limit =
            |view: Pixels, image: Pixels| (0.5 * (1. - view / (image * self.scale))).max(0.);
        let x = limit(viewport.width, fit.width);
        let y = limit(viewport.height, fit.height);
        self.offset.x = self.offset.x.clamp(-x, x);
        self.offset.y = self.offset.y.clamp(-y, y);
    }
}

impl Panel {
    pub(super) fn zoom_controls(&self, cx: &Context<Self>) -> Div {
        let mut bar = row().flex_none().gap_1();
        for (id, symbol, factor) in [
            ("zoom-out", "zoom-out", 0.8),
            ("zoom-reset", "rotate-ccw", 0.),
            ("zoom-in", "zoom-in", 1.25),
        ] {
            let reset = id == "zoom-reset";
            let color = if reset { ACCENT } else { MUTED };
            bar = bar.child(
                tool()
                    .id(id)
                    .px_0()
                    .gap_1()
                    .w(px(if reset { 74. } else { 30. }))
                    .h(px(28.))
                    .child(icon(symbol, if reset { 14. } else { 17. }).text_color(rgb(color)))
                    .when(reset, |v| {
                        v.text_xs()
                            .text_color(rgb(ACCENT))
                            .child(format!("{:.2}×", self.zoom.scale))
                    })
                    .on_click(cx.listener(move |p, _, _, cx| {
                        p.zoom.change(factor, point(0., 0.));
                        cx.notify();
                    })),
            );
        }
        bar
    }

    pub(super) fn zoom_image(&self, frame: Arc<RenderImage>, cx: &Context<Self>) -> Div {
        let mut zoom = self.zoom;
        let local = self.workspace.page.get() == Page::Local;
        let dimensions = frame.size(0);
        let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let measured = bounds.clone();
        let wheel = bounds.clone();
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .when(zoom.scale > 1., |v| {
                v.cursor(if zoom.drag.is_some() {
                    CursorStyle::ClosedHand
                } else {
                    CursorStyle::OpenHand
                })
            })
            .child(
                canvas(
                    move |area, _, _| measured.set(area),
                    move |area, _, window, cx| {
                        if area.size.width <= px(0.) || area.size.height <= px(0.) {
                            return;
                        }
                        let fit = ObjectFit::Contain.get_bounds(area, dimensions).size;
                        zoom.constrain(area.size, fit);
                        let scaled = fit.map(|v| v * zoom.scale);
                        let center = area.center();
                        let origin = point(
                            center.x + scaled.width * (zoom.offset.x - 0.5),
                            center.y + scaled.height * (zoom.offset.y - 0.5),
                        );
                        if let Err(error) = window.paint_image(
                            Bounds::new(origin, scaled),
                            Default::default(),
                            frame,
                            0,
                            false,
                        ) {
                            tracing::warn!(%error,"preview paint failed");
                        }
                        if local {
                            let state=monitor_media::ai::host::state();
                            for p in state.people {
                                let [x,y,r,b]=p.rect;
                                let start=origin+point(scaled.width*x,scaled.height*y);
                                let rect=Bounds::new(start,size(scaled.width*(r-x),scaled.height*(b-y)));
                                if !rect.intersects(&area) { continue; }
                                window.paint_quad(outline(rect,rgb(0x37f0b6),BorderStyle::Solid));
                                let tag=if let Some(name)=state.names.get(&p.profile){format!("{} · P{}",name,p.profile)}else if p.profile>0{format!("P{}",p.profile)}else{format!("#{}",p.id)};
                                let text: SharedString=format!("  {tag}   {:.0}%  ",p.score*100.).into();
                                let run=TextRun{len:text.len(),font:font("Microsoft YaHei UI"),color:rgb(0xffffff).into(),background_color:None,underline:None,strikethrough:None};
                                let line=window.text_system().shape_line(text,px(12.),&[run],None);
                                let pos=point(start.x.min(area.right()-line.width).max(area.left()),(start.y-px(19.)).max(area.top()));
                                window.paint_quad(fill(Bounds::new(pos,size(line.width,px(19.))),rgb(0x08664d)));
                                let _=line.paint(pos,px(19.),window,cx);
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .on_scroll_wheel(cx.listener(move |p, e: &ScrollWheelEvent, _, cx| {
                let lines = match e.delta {
                    ScrollDelta::Lines(d) => d.y / 3.,
                    ScrollDelta::Pixels(d) => d.y / px(60.),
                };
                if lines == 0. {
                    return;
                }
                let area = wheel.get();
                let fit = ObjectFit::Contain.get_bounds(area, dimensions).size;
                let pos = e.position - area.center();
                let z = &mut p.zoom;
                z.constrain(area.size, fit);
                z.change(
                    (lines.clamp(-4., 4.) * 0.15).exp(),
                    point(pos.x / fit.width, pos.y / fit.height),
                );
                z.constrain(area.size, fit);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, e: &MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        p.zoom = Zoom::default();
                    } else if p.zoom.scale > 1. {
                        p.zoom.drag = Some(e.position);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |p, e: &MouseMoveEvent, _, cx| {
                let z = &mut p.zoom;
                let Some(last) = z.drag else {
                    return;
                };
                if e.pressed_button != Some(MouseButton::Left) {
                    z.drag = None;
                    cx.notify();
                    return;
                }
                let area = bounds.get();
                let fit = ObjectFit::Contain.get_bounds(area, dimensions).size;
                z.constrain(area.size, fit);
                let delta = e.position - last;
                z.offset.x += delta.x / (fit.width * z.scale);
                z.offset.y += delta.y / (fit.height * z.scale);
                z.constrain(area.size, fit);
                z.drag = Some(e.position);
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|p, _, _, cx| {
                    p.zoom.drag = None;
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|p, _, _, cx| {
                    if p.zoom.drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Zoom, point, px, size};
    #[test]
    fn anchor_limits_and_reset() {
        let mut z = Zoom::default();
        z.change(2., point(0.25, -0.25));
        assert_eq!(z.offset, point(-0.125, 0.125));
        z.constrain(size(px(800.), px(1000.)), size(px(800.), px(450.)));
        assert_eq!(z.offset.y, 0.);
        z.change(20., point(0., 0.));
        assert_eq!(z.scale, 10.);
        z.offset = point(2., -2.);
        let fit = size(px(800.), px(450.));
        z.constrain(fit, fit);
        assert_eq!(z.offset, point(0.45, -0.45));
        z.change(0., point(0., 0.));
        assert_eq!(z.scale, 1.);
        assert_eq!(z.offset, point(0., 0.));
    }
}
