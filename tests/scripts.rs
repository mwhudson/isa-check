// This file is part of isa-check.
// Copyright (C) 2026 Canonical Ltd
// SPDX-License-Identifier: GPL-3.0-only

//! Build the binaries in each configuration the shell tests need, and run them.
//!
//! The production configuration takes ISA_VARIANT and ISA_VARIANTTABLE from the
//! environment, as a normal build does. The test configurations redirect the
//! paths the binaries use into the test roots, and use the in-tree variant
//! table, so they do not depend on dpkg's contents.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const TEST_SETTINGS: &[&str] =
    &["ISA_CPUINFO_PATH", "ISA_NEXT_INIT_PATH", "ISA_PROC_DIR", "ISA_TEST_EXIT_ON_HALT"];
const TEST_VARIANT: &str = "amd64v3";

fn source_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn work_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(name)
}

fn test_table() -> PathBuf {
    source_dir().join("tests/varianttable")
}

/// A command to build the release binaries with settings into a target
/// directory of their own.
fn build_command(name: &str, settings: &[(&str, &Path)]) -> Command {
    let mut command = Command::new(env::var_os("CARGO").unwrap_or("cargo".into()));

    command.args(["build", "--release", "--offline", "--manifest-path"]);
    command.arg(source_dir().join("Cargo.toml"));
    command.env("CARGO_TARGET_DIR", work_dir(name).join("target"));
    for variable in TEST_SETTINGS {
        command.env_remove(variable);
    }
    for (variable, value) in settings {
        command.env(variable, value);
    }
    command
}

/// Build the release binaries with settings, and return the directory
/// containing them.
fn build(name: &str, settings: &[(&str, &Path)]) -> PathBuf {
    let status = build_command(name, settings).status().unwrap();
    assert!(status.success(), "building the {name} configuration failed");
    work_dir(name).join("target/release")
}

fn run(script: &str, args: &[&Path]) {
    let status = Command::new(source_dir().join("tests").join(script)).args(args).status().unwrap();
    assert!(status.success(), "{script} failed");
}

fn is_variant_build() -> bool {
    env::var_os("ISA_VARIANT").is_some_and(|variant| !variant.is_empty())
}

#[test]
fn production() {
    let binaries = build("production", &[]);
    let script = if is_variant_build() { "check-static.sh" } else { "check-dynamic.sh" };

    run(script, &[&binaries.join("isa-preflight")]);
}

#[test]
fn dracut_module() {
    let binaries = build("production", &[]);

    run("test-dracut-module.sh", &[
        &binaries.join("isa-preflight"),
        &source_dir().join("dracut/95preinit/module-setup.sh"),
    ]);
}

#[test]
fn base() {
    let root = work_dir("base").join("root");
    let binaries = build("base", &[
        ("ISA_VARIANT", Path::new("")),
        ("ISA_NEXT_INIT_PATH", &root.join("next-init")),
        ("ISA_TEST_EXIT_ON_HALT", Path::new("1")),
    ]);

    run("check-dynamic.sh", &[&binaries.join("isa-preflight")]);
    run("run.sh", &[&binaries.join("isa-preflight"), &root, Path::new(""), Path::new("yes")]);
}

#[test]
#[cfg(target_arch = "x86_64")]
fn variant() {
    let root = work_dir("variant").join("root");
    let binaries = build("variant", &[
        ("ISA_VARIANT", Path::new(TEST_VARIANT)),
        ("ISA_VARIANTTABLE", &test_table()),
        ("ISA_NEXT_INIT_PATH", &root.join("next-init")),
        ("ISA_CPUINFO_PATH", &root.join("cpuinfo")),
        ("ISA_PROC_DIR", &root.join("proc")),
        ("ISA_TEST_EXIT_ON_HALT", Path::new("1")),
    ]);
    let table = fs::read_to_string(test_table()).unwrap();
    let flags = table
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .find(|fields| fields.first() == Some(&TEST_VARIANT))
        .unwrap()[2];

    run("check-static.sh", &[&binaries.join("isa-preflight")]);
    run("run.sh", &[&binaries.join("isa-preflight"), &root, Path::new(flags), Path::new("no")]);
}

#[test]
fn check() {
    let root = work_dir("check").join("root");
    let binaries = build("check", &[("ISA_VARIANT", Path::new("")), ("ISA_CPUINFO_PATH", &root.join("cpuinfo"))]);

    run("run-check.sh", &[&binaries.join("isa-check"), &root, &test_table()]);
}

/// A variant build fails, naming the problem, rather than embedding
/// requirements that the checker could never satisfy.
#[test]
#[cfg(target_arch = "x86_64")]
fn rejected_tables() {
    let root = work_dir("rejected");
    let cases: [(&str, &str); 10] = [
        ("amd64v3 amd64 lm,,avx2\n", "invalid feature name \"\""),
        ("amd64v3 amd64 lm,avx2,\n", "invalid feature name \"\""),
        ("amd64v3 amd64 lm,AVX2\n", "invalid feature name \"AVX2\""),
        ("amd64v3 amd64 lm,sse4.1\n", "invalid feature name \"sse4.1\""),
        (&format!("amd64v3 amd64 lm,{}\n", "x".repeat(65)), "invalid feature name"),
        ("amd64v3 arm64 lm\n", "variant amd64v3 is for arm64"),
        ("amd64v3 amd64\n", "expected 3 fields"),
        ("amd64v3 amd64 lm avx2\n", "expected 3 fields"),
        ("amd64v3 amd64 lm\namd64v3 amd64 lm\n", "listed more than once"),
        ("amd64v2 amd64 lm\n", "not present"),
    ];

    fs::create_dir_all(&root).unwrap();
    for (index, (contents, message)) in cases.iter().enumerate() {
        let table = root.join(format!("table{index}"));
        fs::write(&table, contents).unwrap();

        let output = build_command("rejected", &[("ISA_VARIANT", Path::new("amd64v3")), ("ISA_VARIANTTABLE", &table)])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{contents:?} was accepted");
        assert!(stderr.contains(message), "{contents:?} did not report {message:?}:\n{stderr}");
    }
}
