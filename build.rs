// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! Resolve build-time settings into macros (see src/lib.rs), and select and
//! link the freestanding isa-preflight when a variant is requested.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::exit;

const SETTINGS: &[(&str, &str, &str)] = &[
    // (environment variable, macro, default)
    ("ISA_CPUINFO_PATH", "cpuinfo_path", "/proc/cpuinfo"),
    // The dracut module moves the original /init here before installing
    // isa-preflight in its place.
    ("ISA_NEXT_INIT_PATH", "next_init_path", "/next-init"),
    ("ISA_PROC_DIR", "proc_dir", "/proc"),
];

fn setting(name: &str) -> Option<String> {
    println!("cargo::rerun-if-env-changed={name}");
    env::var(name).ok().filter(|value| !value.is_empty())
}

fn fail(message: &str) -> ! {
    eprintln!("error: {message}");
    exit(1);
}

fn define(config: &mut String, name: &str, value: &str) {
    // Debug formatting of a str is a valid Rust string literal.
    writeln!(config, "#[doc(hidden)]\n#[macro_export]\nmacro_rules! {name} {{ () => {{ {value:?} }} }}").unwrap();
}

/// Return the third field of the row naming variant, as awk '$1 == variant { print $3 }'.
fn required_flags(table: &str, variant: &str) -> String {
    let contents =
        fs::read_to_string(table).unwrap_or_else(|error| fail(&format!("could not read {table}: {error}")));
    let mut rows = contents
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .filter(|fields| fields.first() == Some(&variant));
    let flags = match (rows.next(), rows.next()) {
        (Some(fields), None) => fields.get(2).copied().unwrap_or(""),
        (Some(_), Some(_)) => fail(&format!("Variant {variant} is listed more than once in {table}")),
        (None, _) => "",
    };
    if flags.is_empty() {
        fail(&format!("Variant {variant} is not present in {table}"));
    }
    flags.to_owned()
}

fn main() {
    let mut config = String::new();

    println!("cargo::rustc-check-cfg=cfg(preflight_variant, test_exit_on_halt)");
    for (variable, name, default) in SETTINGS {
        define(&mut config, name, &setting(variable).unwrap_or_else(|| (*default).to_owned()));
    }
    // Tests exit instead of halting the machine when a check fails.
    if setting("ISA_TEST_EXIT_ON_HALT").is_some() {
        println!("cargo::rustc-cfg=test_exit_on_halt");
    }

    if let Some(variant) = setting("ISA_VARIANT") {
        let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
        if arch != "x86_64" {
            fail(&format!("Variant builds are not supported on {arch}"));
        }
        let table = setting("ISA_VARIANTTABLE").unwrap_or_else(|| "/usr/share/dpkg/varianttable".to_owned());
        println!("cargo::rerun-if-changed={table}");
        define(&mut config, "preflight_variant", &variant);
        define(&mut config, "preflight_flags", &required_flags(&table, &variant));

        // The freestanding entry point has no libc startup or dynamic
        // relocator. Position-independent code links fine without PIE.
        // Without separate code pages, the file is about half the size.
        println!("cargo::rustc-cfg=preflight_variant");
        for arg in ["-nostartfiles", "-nostdlib", "-static", "-no-pie", "-Wl,-z,noseparate-code"] {
            println!("cargo::rustc-link-arg-bin=isa-preflight={arg}");
        }
    }

    let out_dir = env::var("OUT_DIR").unwrap();
    fs::write(Path::new(&out_dir).join("config.rs"), config).unwrap();
}
