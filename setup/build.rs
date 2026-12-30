use std::env;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write, copy};
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::GzEncoder;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest_dir.parent().unwrap();
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    let arm64_src = root.join("dist").join("mdview-arm64.exe");
    let x64_src = root.join("dist").join("mdview-x64.exe");
    let icon_src = root.join("assets").join("mdview.ico");

    println!("cargo:rerun-if-changed={}", arm64_src.display());
    println!("cargo:rerun-if-changed={}", x64_src.display());
    println!("cargo:rerun-if-changed={}", icon_src.display());

    compress_file(&arm64_src, &out_dir.join("mdview-arm64.exe.gz"), 0xAA64);
    compress_file(&x64_src, &out_dir.join("mdview-x64.exe.gz"), 0x8664);

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon(&icon_src.to_string_lossy());
        res.set("ProductName", "mdview Setup");
        res.set(
            "FileDescription",
            "mdview Installer (ARM64 & x64 Auto-Detect)",
        );
        res.set_manifest(
            r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>"#,
        );
        if let Err(e) = res.compile() {
            panic!("Failed to compile setup resources: {e}");
        }
    }
}

fn pe_machine(reader: &mut (impl Read + Seek)) -> io::Result<u16> {
    let file_len = reader.seek(SeekFrom::End(0))?;
    reader.rewind()?;
    let mut dos = [0u8; 64];
    reader.read_exact(&mut dos)?;
    // e_lfanew points to the PE signature, followed by the COFF Machine field.
    let offset = u32::from_le_bytes(dos[0x3c..].try_into().unwrap());
    if &dos[..2] != b"MZ" || offset < 64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid DOS header",
        ));
    }
    reader.seek(SeekFrom::Start(offset.into()))?;
    let mut header = [0u8; 24];
    reader.read_exact(&mut header)?;
    if &header[..4] != b"PE\0\0" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid PE signature",
        ));
    }
    let machine = u16::from_le_bytes([header[4], header[5]]);
    let num_sections = u16::from_le_bytes([header[6], header[7]]) as usize;
    let optional_size = u16::from_le_bytes([header[20], header[21]]) as usize;
    let characteristics = u16::from_le_bytes([header[22], header[23]]);
    // Must be an executable image (0x0002), not a DLL (0x2000), with a valid PE32+ optional header.
    if (characteristics & 0x0002) == 0
        || (characteristics & 0x2000) != 0
        || optional_size < 112
        || num_sections == 0
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a valid PE32+ executable",
        ));
    }
    let mut opt_buf = vec![0u8; optional_size];
    reader.read_exact(&mut opt_buf)?;
    if u16::from_le_bytes([opt_buf[0], opt_buf[1]]) != 0x020B {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected PE32+ optional header magic",
        ));
    }
    // Validate every section table entry fits inside the actual file length (rejects truncated payloads).
    let mut sec = [0u8; 40];
    for _ in 0..num_sections {
        reader.read_exact(&mut sec)?;
        let raw_size = u32::from_le_bytes([sec[16], sec[17], sec[18], sec[19]]) as u64;
        let raw_ptr = u32::from_le_bytes([sec[20], sec[21], sec[22], sec[23]]) as u64;
        if raw_size > 0
            && raw_ptr
                .checked_add(raw_size)
                .is_none_or(|end| end > file_len)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "truncated PE section data",
            ));
        }
    }
    reader.rewind()?;
    Ok(machine)
}

fn compress_file(src: &Path, dst: &Path, expected_machine: u16) {
    let input =
        File::open(src).unwrap_or_else(|e| panic!("Missing payload {}: {e}", src.display()));
    let mut reader = BufReader::new(input);
    let machine = pe_machine(&mut reader)
        .unwrap_or_else(|e| panic!("Invalid PE payload {}: {e}", src.display()));
    assert_eq!(
        machine,
        expected_machine,
        "Wrong architecture for {}: expected {expected_machine:#06X}, found {machine:#06X}",
        src.display()
    );
    let output =
        File::create(dst).unwrap_or_else(|e| panic!("Failed to create {}: {e}", dst.display()));
    let mut encoder = GzEncoder::new(BufWriter::new(output), Compression::best());
    copy(&mut reader, &mut encoder).expect("Failed to compress payload");
    let mut writer = encoder.finish().expect("Failed to finish gzip stream");
    writer.flush().expect("Failed to flush compressed payload");
}
