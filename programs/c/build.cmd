@echo off
rem Build the C test program with MSVC, both ways it ships the C runtime:
rem in DLLs (/MD) and inside the program (/MT). Needs the Visual Studio
rem Build Tools' C++ workload.
setlocal
set VS=%ProgramFiles(x86)%\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat
if not exist "%VS%" set VS=%ProgramFiles%\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat
call "%VS%" >nul || exit /b 1
cd /d "%~dp0"
cl /nologo /O2 /MD crt.c /Fe:..\..\pe\apps\crt-md.exe /Fo:%TEMP%\crt-md.obj || exit /b 1
cl /nologo /O2 /MT crt.c /Fe:..\..\pe\apps\crt-mt.exe /Fo:%TEMP%\crt-mt.obj || exit /b 1
