param([Parameter(Mandatory)][string]$OutputDirectory)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$cache = Join-Path $root 'target/ai'
New-Item -ItemType Directory -Path $cache -Force | Out-Null
function Get-VerifiedAiFile([string]$File,[string]$Url,[string]$Hash) {
    $path = Join-Path $cache $File
    if (!(Test-Path -LiteralPath $path) -or (Get-FileHash -LiteralPath $path).Hash -ne $Hash) {
        & curl.exe -fsSL --retry 2 --max-time 180 $Url -o $path
        if ($LASTEXITCODE -or (Get-FileHash -LiteralPath $path).Hash -ne $Hash) { throw "Invalid download $File" }
    }
}
Get-VerifiedAiFile 'ort.zip' 'https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime.directml/1.22.0/microsoft.ml.onnxruntime.directml.1.22.0.nupkg' '29F9872D786236B79AA83F94482F3A17C14297E4833768D6D0ED4883EE732E60'
Get-VerifiedAiFile 'yolox_tiny.onnx' 'https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_tiny.onnx' '427CC366D34E27FF7A03E2899B5E3671425C262EA2291F88BB942BC1CC70B0F7'
Get-VerifiedAiFile 'YOLOX-LICENSE.txt' 'https://raw.githubusercontent.com/Megvii-BaseDetection/YOLOX/main/LICENSE' '0EC3668D3274BCF29E8A29E9576D5A2CD96FC78D3C5BEC4387355A796E5D9088'
Get-VerifiedAiFile 'reid.onnx' 'https://huggingface.co/mprib/osnet-ain-x1-0-msmt17-onnx/resolve/306c3dca7875c91a7cbffe48dadc673de73fbb1b/osnet_ain_x1_0_msmt17.onnx' 'F11A8FA82C3980F13F563210DDF197346BBD8D1BD0DCA364C4AD6C4E39794116'
Get-VerifiedAiFile 'OSNet-LICENSE.txt' 'https://raw.githubusercontent.com/KaiyangZhou/deep-person-reid/master/LICENSE' '3AC8CE2A83D170CB1C7C84152E0C1FACA1F187794303514383960D2441716247'
Get-VerifiedAiFile 'face_detection_yunet_2023mar.onnx' 'https://media.githubusercontent.com/media/opencv/opencv_zoo/main/models/face_detection_yunet/face_detection_yunet_2023mar.onnx' '8F2383E4DD3CFBB4553EA8718107FC0423210DC964F9F4280604804ED2552FA4'
Get-VerifiedAiFile 'face_detection_yunet-LICENSE.txt' 'https://raw.githubusercontent.com/opencv/opencv_zoo/main/models/face_detection_yunet/LICENSE' 'C83B8120C50CCBD4C4F96EDF53141BDD566EBB8F8E9227E415326AA1B1ABA958'
Get-VerifiedAiFile 'face_recognition_sface_2021dec.onnx' 'https://media.githubusercontent.com/media/opencv/opencv_zoo/main/models/face_recognition_sface/face_recognition_sface_2021dec.onnx' '0BA9FBFA01B5270C96627C4EF784DA859931E02F04419C829E83484087C34E79'
Get-VerifiedAiFile 'face_recognition_sface-LICENSE.txt' 'https://raw.githubusercontent.com/opencv/opencv_zoo/main/models/face_recognition_sface/LICENSE' 'CFC7749B96F63BD31C3C42B5C471BF756814053E847C10F3EB003417BC523D30'
Get-VerifiedAiFile 'pose.onnx' 'https://media.githubusercontent.com/media/opencv/opencv_zoo/main/models/pose_estimation_mediapipe/pose_estimation_mediapipe_2023mar.onnx' '9D89C599319A18FB7D2E28451A883476164543182BAFCA5F09EB2CF767ED2F3F'
Get-VerifiedAiFile 'Pose-LICENSE.txt' 'https://raw.githubusercontent.com/opencv/opencv_zoo/main/models/pose_estimation_mediapipe/LICENSE' '58D1E17FFE5109A7AE296CAAFCADFDBE6A7D176F0BC4AB01E12A689B0499D8BD'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip=[IO.Compression.ZipFile]::OpenRead("$cache/ort.zip")
try {
    foreach($name in @("runtimes/win-x64/native/onnxruntime.dll","LICENSE","ThirdPartyNotices.txt")){
        $dest = if($name -eq 'LICENSE') {'ONNXRuntime-LICENSE.txt'} else {[IO.Path]::GetFileName($name)}
        [IO.Compression.ZipFileExtensions]::ExtractToFile($zip.GetEntry($name),"$cache/$dest",$true)
    }
} finally { $zip.Dispose() }
Copy-Item -LiteralPath "$root/target/release/monitor-ai.exe" -Destination $OutputDirectory -Force
foreach($name in @('pose.onnx','Pose-LICENSE.txt','face_detection_yunet_2023mar.onnx','face_recognition_sface_2021dec.onnx','face_detection_yunet-LICENSE.txt','face_recognition_sface-LICENSE.txt','reid.onnx','OSNet-LICENSE.txt','yolox_tiny.onnx','YOLOX-LICENSE.txt','onnxruntime.dll','ONNXRuntime-LICENSE.txt','ThirdPartyNotices.txt')){
    Copy-Item -LiteralPath "$cache/$name" -Destination $OutputDirectory -Force
    Join-Path $OutputDirectory $name
}
Join-Path $OutputDirectory 'monitor-ai.exe'
