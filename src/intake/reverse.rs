//! Static REA evidence only. Never execute the selected binary or invent source lines for it.

use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

const MAX_BYTES: u64 = 16 * 1024 * 1024;

fn native_magic(head: [u8; 4]) -> bool {
    matches!(
        head,
        [0x7f, b'E', b'L', b'F']
            | [b'M', b'Z', _, _]
            | [0xfe, 0xed, 0xfa, 0xce | 0xcf]
            | [0xce | 0xcf, 0xfa, 0xed, 0xfe]
            | [0xca, 0xfe, 0xba, 0xbe | 0xbf]
            | [0xbe | 0xbf, 0xba, 0xfe, 0xca]
    )
}

pub(super) fn inspect(path: &Path, relative: &str, length: u64) -> Option<Value> {
    let mut file = File::open(path).ok()?;
    let mut header = [0; 4];
    file.read_exact(&mut header).ok()?;
    if !native_magic(header)
        || path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("class"))
    {
        return None;
    }
    if length > MAX_BYTES {
        return Some(json!({"path":relative,"route":"rea", "status":"too_large"}));
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if u64::try_from(bytes.len()).ok()? > MAX_BYTES {
        return Some(json!({"path":relative,"route":"rea", "status":"too_large"}));
    }
    let digest = super::hash(&bytes);
    let evidence = inspect_copy(&bytes).filter(|record| {
        record["operation"] == "inspect_artifact"
            && record["subject"]["identity"]["sha256"].as_str() == digest.strip_prefix("sha256:")
    });
    let Some(evidence) = evidence else {
        return Some(json!({"path":relative,"hash":digest,"route":"rea","status":"unverified"}));
    };
    let identity = &evidence["subject"]["identity"];
    // Fixed vocabulary only: do not render arbitrary fields or decompiled content.
    let format = identity["format"]
        .as_str()
        .filter(|f| matches!(*f, "mach-o" | "elf" | "pe" | "mach-o-universal"));
    let arch = identity["architecture"].as_str().filter(|a| {
        matches!(
            *a,
            "arm64" | "arm" | "x86" | "x86_64" | "mips" | "riscv64" | "ppc" | "ppc64"
        )
    });
    Some(json!({
        "path":relative, "hash":digest, "byte_start":0, "byte_end_exclusive":bytes.len(),
        "route":"rea inspect-artifact", "status": if format.is_some() {"observed"} else {"unverified"},
        "format":format, "architecture":arch,
    }))
}

fn inspect_copy(bytes: &[u8]) -> Option<Value> {
    // Isolate the snapshot so REA cannot inventory unrelated siblings in the repo.
    let dir = tempfile::tempdir().ok()?;
    let input = dir.path().join("artifact.bin");
    fs::write(&input, bytes).ok()?;
    let output = tempfile::tempfile().ok()?;
    let mut read = output.try_clone().ok()?;
    let mut child = Command::new("rea")
        .arg("inspect-artifact")
        .arg(&input)
        .args(["--format", "json", "--no-retain"])
        .current_dir(dir.path())
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    read.seek(SeekFrom::Start(0)).ok()?;
    serde_json::from_reader(read.take(1024 * 1024)).ok()
}
