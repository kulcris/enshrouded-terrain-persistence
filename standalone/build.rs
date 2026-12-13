use std::{env, fmt::Write, fs, path::PathBuf};
fn main() {
    println!("cargo:rerun-if-changed=powrprof.exports");
    let text = fs::read_to_string("powrprof.exports").unwrap();
    let names: Vec<_> = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let mut code = format!("const EXPORTS: [&str; {}] = [", names.len());
    for name in &names {
        write!(code, "\"{name}\\0\",").unwrap();
    }
    code.push_str("];\ncore::arch::global_asm!(\n");
    for (i, name) in names.iter().enumerate() {
        writeln!(code,"\".globl tp_proxy_{name}\", \"tp_proxy_{name}:\", \"jmp qword ptr [rip + {{table}} + {}]\",",i*8).unwrap();
    }
    code.push_str("table = sym FORWARDS);\n");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("proxy.rs"), code).unwrap();
    let mut def = String::from("EXPORTS\n");
    for name in &names {
        writeln!(def, "{name}=tp_proxy_{name}").unwrap();
    }
    fs::write(out.join("powrprof.def"), def).unwrap();
    if env::var("TARGET").unwrap().ends_with("windows-gnu") {
        println!(
            "cargo:rustc-cdylib-link-arg={}",
            out.join("powrprof.def").display()
        );
    }
    if env::var("TARGET").unwrap().ends_with("windows-msvc") {
        println!(
            "cargo:rustc-cdylib-link-arg=/DEF:{}",
            out.join("powrprof.def").display()
        );
    }
}
