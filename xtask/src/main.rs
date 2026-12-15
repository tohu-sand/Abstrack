//! Tasks that need more than cargo: fetching PDFium and building the installer.
//! Usage: cargo xtask fetch-pdfium [target ...] | cargo xtask dist

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;

const PDFIUM_RELEASE: &str = "chromium/8125";
/// Builds from bblanchon/pdfium-binaries and the SHA-256 of each archive.
const PDFIUM: &[(&str, &str)] = &[
    ("win-x64", "9a964261760cff52570aabf038ab346d3a5034dd8b30d0d5fe8861235d356b8b"),
    ("win-arm64", "d394ba61991fb53f4d87f70988035f337d9e73f2bd2c3c1b966df8c43fcabb05"),
    ("mac-arm64", "4939bd935ac83ddc09a3a4f038bc43a19cea1660316a3667f26cb07a070e139d"),
    ("mac-x64", "8a5193535b80c7215d8932f6647ae5097465b6dba2811602c21e120c2af112b0"),
    ("mac-univ", "0cf06803b9a4acc489fc967a1b05990622ca1cf41fa027ff9cc89eeab9b19279"),
];

const NSIS_VERSION: &str = "3.13";
const NSIS_SHA256: &str = "ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let done = match args.first().map(String::as_str) {
        Some("fetch-pdfium") => fetch_pdfium(&args[1..]),
        Some("dist") => dist(),
        _ => Err("usage: cargo xtask fetch-pdfium [target ...] | cargo xtask dist".to_string()),
    };
    if let Err(e) = done {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask sits in the repository").to_path_buf()
}

fn current_target() -> Result<&'static str, String> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok("win-x64"),
        ("windows", "aarch64") => Ok("win-arm64"),
        ("macos", "x86_64") => Ok("mac-x64"),
        ("macos", "aarch64") => Ok("mac-arm64"),
        (os, arch) => Err(format!("no PDFium build is pinned for {os} on {arch}")),
    }
}

/// curl and tar come with Windows and macOS. On Windows the copies of the
/// system are named in full: a tar from a Unix-like shell earlier in PATH
/// reads a drive letter as a remote host and cannot unpack zip.
fn system_tool(name: &str) -> PathBuf {
    match std::env::var_os("SystemRoot") {
        Some(windows) if cfg!(windows) => Path::new(&windows).join("System32").join(format!("{name}.exe")),
        _ => PathBuf::from(name),
    }
}

fn run(command: &mut Command) -> Result<(), String> {
    let status = command.status().map_err(|e| format!("could not start {:?}: {e}", command.get_program()))?;
    if status.success() { Ok(()) } else { Err(format!("{:?} failed: {status}", command.get_program())) }
}

fn sha256(path: &Path) -> Result<String, String> {
    let data = std::fs::read(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
    Ok(Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect())
}

/// Downloads `url`, checks it against `expected` and unpacks it into `dir`,
/// which is replaced. Nothing is unpacked from an archive that does not match.
fn fetch(url: &str, expected: &str, dir: &Path) -> Result<(), String> {
    println!("downloading {url}");
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let archive = dir.join("download");
    run(Command::new(system_tool("curl")).args(["--fail", "--silent", "--show-error", "--location", "--output"]).arg(&archive).arg(url))?;
    let actual = sha256(&archive)?;
    if actual != expected {
        let _ = std::fs::remove_file(&archive);
        return Err(format!("sha256 mismatch for {url}: expected {expected}, got {actual}"));
    }
    run(Command::new(system_tool("tar")).arg("-xf").arg(&archive).arg("-C").arg(dir))?;
    std::fs::remove_file(&archive).map_err(|e| format!("could not remove {}: {e}", archive.display()))
}

/// Unpacks into vendor/`name` what `fetch` gets, unless that exact archive is there already.
fn vendored(name: &str, url: &str, expected: &str) -> Result<PathBuf, String> {
    let dir = root().join("vendor").join(name);
    let marker = dir.join(".sha256");
    if std::fs::read_to_string(&marker).is_ok_and(|have| have.trim() == expected) {
        return Ok(dir);
    }
    fetch(url, expected, &dir)?;
    std::fs::write(&marker, expected).map_err(|e| format!("could not write {}: {e}", marker.display()))?;
    Ok(dir)
}

fn pdfium(target: &str) -> Result<PathBuf, String> {
    let (_, expected) = PDFIUM.iter().find(|(name, _)| *name == target).ok_or(format!("unknown target: {target}"))?;
    let url = format!("https://github.com/bblanchon/pdfium-binaries/releases/download/{PDFIUM_RELEASE}/pdfium-{target}.tgz");
    vendored(&format!("pdfium/{target}"), &url, expected)
}

fn fetch_pdfium(targets: &[String]) -> Result<(), String> {
    if targets.is_empty() {
        return pdfium(current_target()?).map(|_| ());
    }
    targets.iter().try_for_each(|target| pdfium(target).map(|_| ()))
}

/// The version of the program, from its manifest.
fn version() -> Result<String, String> {
    let manifest = root().join("app/Cargo.toml");
    let text = std::fs::read_to_string(&manifest).map_err(|e| format!("could not read {}: {e}", manifest.display()))?;
    text.lines()
        .find_map(|line| line.strip_prefix("version = \""))
        .and_then(|rest| rest.split('"').next())
        .map(str::to_string)
        .ok_or(format!("no version in {}", manifest.display()))
}

fn dist() -> Result<(), String> {
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return Err("dist builds the Windows x64 installer and has to run there".to_string());
    }
    let root = root();
    let version = version()?;
    let pdfium = pdfium("win-x64")?;
    let url = format!("https://downloads.sourceforge.net/project/nsis/NSIS%203/{NSIS_VERSION}/nsis-{NSIS_VERSION}.zip");
    let makensis = vendored("nsis", &url, NSIS_SHA256)?.join(format!("nsis-{NSIS_VERSION}")).join("makensis.exe");

    // The paths of dependencies end up in panic messages inside the program.
    // The home folder in them becomes "~", so that the program handed out
    // does not carry the account name of the machine that built it.
    // The encoded form keeps a home folder with spaces in one argument.
    let home = std::env::var("USERPROFILE").map_err(|_| "USERPROFILE is not set".to_string())?;
    let mut flags: Vec<String> = match std::env::var("CARGO_ENCODED_RUSTFLAGS") {
        Ok(encoded) => encoded.split('\x1f').map(str::to_string).collect(),
        Err(_) => std::env::var("RUSTFLAGS").unwrap_or_default().split_whitespace().map(str::to_string).collect(),
    };
    flags.retain(|flag| !flag.is_empty());
    flags.push(format!("--remap-path-prefix={home}=~"));
    run(Command::new(env!("CARGO"))
        .current_dir(&root)
        .args(["build", "--release", "--locked", "-p", "abstrack"])
        .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"))
        .env_remove("RUSTFLAGS"))?;

    let out = root.join("target/release/bundle/nsis");
    std::fs::create_dir_all(&out).map_err(|e| format!("could not create {}: {e}", out.display()))?;
    let installer = out.join(format!("Abstrack_{version}_x64-setup.exe"));
    run(Command::new(makensis)
        .args(["/V2", "/INPUTCHARSET", "UTF8"])
        .arg(format!("/DVERSION={version}"))
        .arg(format!("/DROOT={}", root.display()))
        .arg(format!("/DPDFIUM={}", pdfium.display()))
        .arg(format!("/DOUTFILE={}", installer.display()))
        .arg(root.join("installer/windows.nsi")))?;
    println!("{}", installer.display());
    println!("SHA-256: {}", sha256(&installer)?);
    Ok(())
}
