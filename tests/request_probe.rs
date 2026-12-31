// SPDX-License-Identifier: GPL-3.0-or-later
//! Record arguments inside a disposable test fixture. No network or process launches.
use std::{env, fs, io, path::Path};

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    #[cfg(client)]
    {
        if !Path::new("test-client").is_file() {
            return Err(io::Error::other("Outside the CLI fixture"));
        }
        fs::write("request", args.join("\n"))
    }
    #[cfg(not(client))]
    {
        use io::Write;
        if !Path::new("test-installation").is_file() {
            return Err(io::Error::other("Outside the update fixture"));
        }
        let mut requests = fs::OpenOptions::new().append(true).open("requests.txt")?;
        writeln!(requests, "{}", args.join(" "))?;
        if args.len() == 2 && args[0] == "--versions" {
            let page = if args[1] == "1" { "one" } else { "two" };
            println!(r#"{{"more":true,"items":[{{"label":"Test release {page}","tag":"test"}}]}}"#);
        }
        Ok(())
    }
}
