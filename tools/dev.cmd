@echo off
rem Dev environment for DORYX Mod Manager: portable MSVC + Rust on D:, nothing on C:, user PATH untouched.
rem Usage: tools\dev.cmd <command> [args]   e.g.  tools\dev.cmd cargo build
call "D:\Dev\Toolchains\msvc\setup_x64.bat"
set "RUSTUP_HOME=D:\Dev\Toolchains\rustup"
set "CARGO_HOME=D:\Dev\Toolchains\cargo"
set "PATH=D:\Dev\Toolchains\cargo\bin;%PATH%"
set "npm_config_cache=D:\Dev\Toolchains\npm-cache"
if "%~1"=="" (cmd /k) else (%*)
