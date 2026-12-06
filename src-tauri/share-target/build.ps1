# 打出微信「转发到其他应用 → 囤囤鼠」用的 sparse package，签好名放在本目录，编译时内嵌进 nuttle.exe。
# 注册不再手动跑脚本：应用里「平台 → 微信 → 聊天记录」点「启用」，按当前程序所在目录注册（首次要管理员确认一次，信任下面的证书）。
# 只有改了 AppxManifest.xml 或图标才需要重跑本脚本（开发机，要 Windows SDK 的 makeappx / signtool）：
#   powershell -ExecutionPolicy Bypass -File src-tauri\share-target\build.ps1
# 签名：本机自签证书 CN=Nuttle Share Dev（私钥只在开发机；没有就生成一个，3 年有效）。
# ponytail: 自签证书要用户信任到「受信任的人」；换正式代码签名证书后（handoff：签名路线待定）只需改这里的签名一步
$ErrorActionPreference = 'Stop'

$subject = 'CN=Nuttle Share Dev'
$cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object { $_.Subject -eq $subject -and $_.HasPrivateKey -and $_.NotAfter -gt (Get-Date) } | Select-Object -First 1
if (-not $cert) {
    $cert = New-SelfSignedCertificate -Type Custom -Subject $subject -KeyUsage DigitalSignature -CertStoreLocation Cert:\CurrentUser\My `
        -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}') -NotAfter (Get-Date).AddYears(3)
}

$sdk = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin\*\x64\makeappx.exe' | Sort-Object FullName -Descending | Select-Object -First 1
if (-not $sdk) { throw '没找到 Windows SDK（makeappx.exe），装 VS Build Tools 的 C++ 桌面开发' }
$bin = $sdk.DirectoryName

$stage = Join-Path $env:TEMP "nuttle-share-$PID"
$icons = Join-Path $PSScriptRoot '..\icons'
New-Item -ItemType Directory -Force "$stage\pkg\Assets" | Out-Null
try {
    (Get-Content "$PSScriptRoot\AppxManifest.xml" -Raw -Encoding utf8).Replace('__PUBLISHER__', $subject) |
        Set-Content "$stage\pkg\AppxManifest.xml" -Encoding utf8
    'Square44x44Logo.png', 'Square150x150Logo.png', 'StoreLogo.png' | ForEach-Object { Copy-Item "$icons\$_" "$stage\pkg\Assets\" }
    & "$bin\makeappx.exe" pack /o /nv /d "$stage\pkg" /p "$PSScriptRoot\nuttle-share.msix" | Out-Null
    if ($LASTEXITCODE) { throw "makeappx 失败：$LASTEXITCODE" }
    & "$bin\signtool.exe" sign /q /fd SHA256 /sha1 $cert.Thumbprint "$PSScriptRoot\nuttle-share.msix"
    if ($LASTEXITCODE) { throw "signtool 失败：$LASTEXITCODE" }
    Export-Certificate -Cert $cert -FilePath "$PSScriptRoot\nuttle-share.cer" | Out-Null
    "nuttle-share.msix / nuttle-share.cer 已更新（证书指纹 $($cert.Thumbprint)）"
} finally {
    Remove-Item -Recurse -Force $stage
}
