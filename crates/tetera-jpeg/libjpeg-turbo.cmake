# A CMake toolchain file for libjpeg-turbo's build, which turbojpeg-sys runs through the
# cmake crate (ADR-0018). `.cargo/config.toml` names it, in the cmake crate's variable
# CMAKE_TOOLCHAIN_FILE_x86_64-pc-windows-msvc.
#
# libjpeg-turbo links the static C run-time (/MT) unless WITH_CRT_DLL is on, and
# turbojpeg-sys doesn't turn it on, while Rust links the DLL one (/MD). With both, the
# linker warns (LNK4098) in every crate that links libjpeg-turbo. CMake reads this file at
# the project's start, before libjpeg-turbo's option() would set WITH_CRT_DLL off.
set(WITH_CRT_DLL ON CACHE BOOL "Link the C run-time DLL, as Rust does" FORCE)
