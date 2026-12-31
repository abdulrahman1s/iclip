use anyhow::{Result, bail};
use iclip::{bridge, mount, pair, session};

const USAGE: &str =
    "usage: iclip pair | mount <image folder> | bridge | session <socket> | --version";

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--version"] => {
            println!("iclip {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["pair"] => pair::run().await,
        ["mount", folder] => mount::run(folder.as_ref()).await,
        ["bridge"] => bridge::run().await,
        ["session", socket] => session::run(socket.as_ref()).await,
        _ => bail!(USAGE),
    }
}
