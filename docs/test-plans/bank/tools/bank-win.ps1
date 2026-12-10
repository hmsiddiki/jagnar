# Windows setup for the bank's WNMP plans. usage: powershell -File bank-win.ps1 b7|b8|clean7|clean8
# The database login is read from qpfixbase's config.php and never printed.
param([string]$what)
$ErrorActionPreference = 'Stop'
$www = 'E:\Wnmp\nginx-bins\default\www'
$bin = 'E:\Wnmp\mariadb-bins\default\bin'
$bank = Split-Path -Parent $PSScriptRoot
$cfg = Get-Content "$www\qpfixbase\config.php" -Raw
if ($cfg -notmatch "'db_pass'\s*=>\s*'([^']*)'") { throw 'no db_pass in qpfixbase config' }
$env:MYSQL_PWD = $Matches[1]
function Sql([string]$q) { & "$bin\mariadb.exe" -h 127.0.0.1 -u root -e $q; if ($LASTEXITCODE) { throw "sql failed: $q" } }
switch ($what) {
  'b7' {
    $d = "$www\bank-guestbook"
    & 'C:\Program Files\Git\bin\bash.exe' "$bank/make.sh" b7-php-guestbook ($d -replace '\\', '/')
    $c = Get-Content "$d\config.php" -Raw
    [IO.File]::WriteAllText("$d\config.php", $c.Replace('__DB_PASS__', $env:MYSQL_PWD))
    Sql 'DROP DATABASE IF EXISTS bank_guestbook; CREATE DATABASE bank_guestbook CHARACTER SET utf8mb4'
    Get-Content "$d\schema.sql" -Raw | & "$bin\mariadb.exe" -h 127.0.0.1 -u root bank_guestbook
    # config.php is part of the start commit with the placeholder; keep the filled file out of git's eye.
    git -C $d update-index --assume-unchanged config.php
    (Invoke-WebRequest -UseBasicParsing http://localhost/bank-guestbook/).Content.Contains('Test Customer')
  }
  'b8' {
    $d = "$www\bank-qpfixbase"
    if (Test-Path $d) { throw "$d exists" }
    robocopy "$www\qpfixbase" $d /E /XD .jagnar .playwright-mcp /NFL /NDL /NJH /NJS /NP | Out-Null
    Sql 'DROP DATABASE IF EXISTS bank_qpfixbase; CREATE DATABASE bank_qpfixbase CHARACTER SET utf8mb4'
    $dump = "$env:TEMP\bank-qpfixbase.sql"
    & "$bin\mariadb-dump.exe" -h 127.0.0.1 -u root --single-transaction --result-file=$dump qpfixbase
    & "$bin\mariadb.exe" -h 127.0.0.1 -u root bank_qpfixbase -e "source $($dump -replace '\\','/')"
    Remove-Item $dump
    $c = Get-Content "$d\config.php" -Raw
    $c = $c.Replace("'db_name' => 'qpfixbase'", "'db_name' => 'bank_qpfixbase'").Replace('aloelo.dev/qpfixbase', 'aloelo.dev/bank-qpfixbase')
    [IO.File]::WriteAllText("$d\config.php", $c)
    try { Sql "UPDATE bank_qpfixbase.qp_options SET option_value = REPLACE(option_value, '/qpfixbase', '/bank-qpfixbase') WHERE option_value LIKE '%aloelo.dev/qpfixbase%'" } catch { 'no qp_options site address to change' }
    Set-Location $d
    if (-not (Test-Path .git)) { git init -q; git add -A; git -c user.name='Bank Test' -c user.email='bank@test.invalid' commit -qm start }
    'copied ' + ((Get-ChildItem $d -Recurse -File | Measure-Object).Count) + ' files'
  }
  'clean7' { Remove-Item -Recurse -Force "$www\bank-guestbook"; Sql 'DROP DATABASE IF EXISTS bank_guestbook' }
  'clean8' { Remove-Item -Recurse -Force "$www\bank-qpfixbase"; Sql 'DROP DATABASE IF EXISTS bank_qpfixbase' }
}
