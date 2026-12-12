//! `dxmod-setup-pack <DXMod-Setup.exe> <dist folder> <version> <out.exe>` — appends the payload
//! (a zip of the dist folder, normally `dist-release\DXMod\`) to the setup exe and writes the
//! result; then reads it back the way the installer does. Used by `tools\package-setup.sh`.

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [setup, dist, version, out] = args.as_slice() else {
        eprintln!("usage: dxmod-setup-pack <DXMod-Setup.exe> <dist folder> <version> <out.exe>");
        return ExitCode::from(2);
    };
    match dxmod_setup::payload::pack(Path::new(setup), Path::new(dist), version, Path::new(out)) {
        Ok(s) => {
            println!(
                "packed {} files ({} bytes unpacked) into a {}-byte zip; setup {} bytes + payload = {} bytes: {}",
                s.files, s.unpacked_bytes, s.zip_bytes, s.exe_bytes, s.out_bytes, out
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("dxmod-setup-pack: {e}");
            ExitCode::FAILURE
        }
    }
}
