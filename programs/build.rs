// The Windows test program is a console program, as MSVC and MinGW build them;
// the others are IronMind programs, which the UEFI target marks as such.
fn main() {
    println!("cargo:rustc-link-arg-bin=winapi=/SUBSYSTEM:CONSOLE");
}
