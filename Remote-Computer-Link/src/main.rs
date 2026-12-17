//! The program run on a computer: it links the computer to Remote-Computer,
//! and does what its users ask of it, by shell and by screen.

fn main() {
    eprintln!("usage: remote-computer-link --url <address> --key <key>");
    std::process::exit(2);
}
