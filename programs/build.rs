// The Windows test program is a console program, as MSVC and MinGW build them;
// the others are IronMind programs, which the UEFI target marks as such.
fn main() {
    println!("cargo:rustc-link-arg-bin=winapi=/SUBSYSTEM:CONSOLE");
    // The C runtime offers each function under the name programs import it by;
    // `crt.rs` defines it as crt_<name>.
    for name in CRT {
        println!("cargo:rustc-link-arg-bin=crt=/EXPORT:{name}=crt_{name}");
    }
    for (name, to) in CRT_SAME {
        println!("cargo:rustc-link-arg-bin=crt=/EXPORT:{name}=crt_{to}");
    }
}

const CRT: &[&str] = &[
    "malloc", "calloc", "realloc", "free", "memcpy", "memmove", "memset", "memcmp", "memchr",
    "strlen", "strcmp", "strncmp", "strcpy", "strncpy", "strcat", "strchr", "strrchr", "strstr",
    "strtol", "strtoll", "atoi", "qsort",
    "__acrt_iob_func", "__iob_func", "fopen", "fclose", "fflush", "fgetc", "ungetc", "fgets", "fread", "fwrite",
    "fputs", "fputc", "putchar", "puts", "feof",
    "__stdio_common_vfprintf", "__stdio_common_vsprintf", "vfprintf", "vprintf", "vsnprintf",
    "printf", "fprintf", "sprintf", "snprintf",
    "_configure_narrow_argv", "__p___argc", "__p___argv", "_get_initial_narrow_environment", "__p__commode",
    "_initterm", "_initterm_e", "_initialize_onexit_table", "_register_onexit_function", "_execute_onexit_table",
    "_crt_atexit", "exit", "_exit", "_cexit", "abort", "__C_specific_handler", "__current_exception",
];

/// (name, the function that serves it)
const CRT_SAME: &[(&str, &str)] = &[
    ("_set_app_type", "_nothing"), ("__setusermatherr", "_nothing"), ("_configthreadlocale", "_nothing"),
    ("_set_fmode", "_nothing"), ("_set_new_mode", "_nothing"), ("_initialize_narrow_environment", "_nothing"),
    ("_register_thread_local_exe_atexit_callback", "_nothing"), ("_c_exit", "_nothing"), ("_seh_filter_exe", "_nothing"),
    ("__current_exception_context", "__current_exception"), ("terminate", "abort"), ("getc", "fgetc"), ("putc", "fputc"),
    ("atexit", "_crt_atexit"), ("_vsnprintf", "vsnprintf"), ("strtoul", "strtoll"),
    ("_strtoi64", "strtoll"), ("_atoi64", "strtoll"),
];
