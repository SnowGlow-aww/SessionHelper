# Windows 的截图与启动检查，在 CI 中运行：desktop/scripts/shots.ps1 <文件夹>
#
# 截图：以演示数据依次拍下 scenes.json 中的各场景。
# 启动检查：静默安装后不带参数启动，二十秒后须仍在运行，再以 --quit 退出并卸载。只应在用后即弃的机器上运行。
param([Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
$Out = (New-Item -ItemType Directory -Force $Out).FullName
Set-Location (Join-Path $PSScriptRoot '..')
$release = 'src-tauri/target/release'
$script:failed = $false

function Fail([string]$reason) { Write-Host "::error::$reason"; $script:failed = $true }

# 应用没有自己的控制台，因此须明确等待，并把输出写入文件
function Invoke-App([string]$program, [string[]]$arguments, [int]$seconds, [string]$name) {
  $process = Start-Process $program -ArgumentList $arguments -PassThru -NoNewWindow -RedirectStandardOutput "$Out/$name.out.log" -RedirectStandardError "$Out/$name.err.log"
  # 先取得句柄，否则结束后读不到退出码
  $null = $process.Handle
  if (-not $process.WaitForExit($seconds * 1000)) { $process.Kill($true); Fail "$name 超时"; return }
  Get-Content "$Out/$name.out.log", "$Out/$name.err.log"
  if ($process.ExitCode -ne 0) { Fail "$name 的退出码为 $($process.ExitCode)" }
}

Write-Host '── 截图 ──'
Invoke-App (Resolve-Path "$release/sessions-helper.exe") @('--shot', "`"$Out`"", '--scenes', 'scripts/scenes.json') 900 'shots'
$expected = (Get-Content scripts/scenes.json -Raw -Encoding utf8 | ConvertFrom-Json).Count
$found = @(Get-ChildItem $Out -Filter *.png | Where-Object Length -gt 2kb).Count
Write-Host "$found / $expected 张"
if ($found -ne $expected) { Fail '截图不全' }

Write-Host '── 安装 ──'
$setup = (Get-ChildItem "$release/bundle/nsis" -Filter *.exe | Select-Object -First 1).FullName
$install = Start-Process $setup -ArgumentList '/S' -PassThru -Wait
if ($install.ExitCode -ne 0) { Fail "安装程序的退出码为 $($install.ExitCode)" }
$folder = Join-Path $env:LOCALAPPDATA 'Sessions Helper'
$program = Join-Path $folder 'sessions-helper.exe'
if (-not (Test-Path $program)) { Fail "没有安装到 $folder"; exit 1 }

Write-Host '── 启动 ──'
$running = Start-Process $program -PassThru
$null = $running.Handle
Start-Sleep 20
if ($running.HasExited) { Fail "启动后即退出，退出码为 $($running.ExitCode)" }
else {
  # 整个屏幕，供查看标题栏与通知区域
  Add-Type -AssemblyName System.Windows.Forms, System.Drawing
  $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $image = New-Object System.Drawing.Bitmap $bounds.Width, $bounds.Height
  try { [System.Drawing.Graphics]::FromImage($image).CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size); $image.Save("$Out/start.png") } catch { Write-Host "没有截到屏幕：$_" }
  Invoke-App $program @('--quit') 40 'quit'
  if (-not $running.WaitForExit(20000)) { Fail '没有退出'; $running.Kill($true) }
  elseif ($running.ExitCode -ne 0) { Fail "应用的退出码为 $($running.ExitCode)" }
}

Write-Host '── 卸载 ──'
$uninstall = Start-Process (Join-Path $folder 'uninstall.exe') -ArgumentList '/S' -PassThru -Wait
if ($uninstall.ExitCode -ne 0) { Fail "卸载程序的退出码为 $($uninstall.ExitCode)" }
# 卸载程序会复制自身后返回，真正的删除稍后完成
foreach ($i in 1..50) { if (-not (Test-Path $program)) { break }; Start-Sleep -Milliseconds 200 }
if (Test-Path $program) { Fail '卸载后仍有残留' }

if ($script:failed) { exit 1 }
