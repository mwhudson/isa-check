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

/// Build the release binaries with settings into their own target directory,
/// and return the directory containing them.
fn build(name: &str, settings: &[(&str, &Path)]) -> PathBuf {
    let target_dir = work_dir(name).join("target");
    let mut command = Command::new(env::var_os("CARGO").unwrap_or("cargo".into()));

    command.args(["build", "--release", "--offline", "--manifest-path"]);
    command.arg(source_dir().join("Cargo.toml"));
    command.env("CARGO_TARGET_DIR", &target_dir);
    for variable in TEST_SETTINGS {
        command.env_remove(variable);
    }
    for (variable, value) in settings {
        command.env(variable, value);
    }
    let status = command.status().unwrap();
    assert!(status.success(), "building the {name} configuration failed");
    target_dir.join("release")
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
    let table = std::fs::read_to_string(test_table()).unwrap();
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
