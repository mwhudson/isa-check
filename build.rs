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

/// The only dpkg architecture with variants the freestanding checker supports.
const VARIANT_ARCH: &str = "amd64";

/// The longest feature name the checker accepts, as cpuinfo::FEATURE_NAME_MAX.
const FEATURE_NAME_MAX: usize = 64;

/// Whether name could be a feature in cpuinfo. Kernel flag names use only
/// these characters, so a requirement with any other could never be met and
/// the checker would halt every boot.
fn is_feature_name(name: &str) -> bool {
    (1..=FEATURE_NAME_MAX).contains(&name.len())
        && name.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

/// Return the required features of variant from its row of the table, as
/// "VARIANT ARCH FEATURE,FEATURE,...", checking that the checker built from
/// them can be satisfied.
fn required_flags(table: &str, variant: &str) -> String {
    let contents =
        fs::read_to_string(table).unwrap_or_else(|error| fail(&format!("could not read {table}: {error}")));
    let mut rows = contents
        .lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line.split_whitespace().collect::<Vec<_>>()))
        .filter(|(_, fields)| fields.first() == Some(&variant));
    let (line, fields) = match (rows.next(), rows.next()) {
        (Some(row), None) => row,
        (Some(_), Some(_)) => fail(&format!("Variant {variant} is listed more than once in {table}")),
        (None, _) => fail(&format!("Variant {variant} is not present in {table}")),
    };
    let row = format!("{table}:{line}");

    let [_, arch, flags] = fields[..] else {
        fail(&format!("{row}: expected 3 fields (variant, architecture, features), found {}", fields.len()));
    };
    if arch != VARIANT_ARCH {
        fail(&format!("{row}: variant {variant} is for {arch}, but variant builds support only {VARIANT_ARCH}"));
    }
    if let Some(name) = flags.split(',').find(|name| !is_feature_name(name)) {
        fail(&format!("{row}: invalid feature name {name:?} in {flags}"));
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
        // The checker uses the x86-64 syscall ABI, which x32 does not.
        let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
        let pointer_width = env::var("CARGO_CFG_TARGET_POINTER_WIDTH").unwrap();
        if arch != "x86_64" || pointer_width != "64" {
            fail(&format!("Variant builds are not supported on {arch} with {pointer_width}-bit pointers"));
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
