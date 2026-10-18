//! Provision the current OS user's native vault. Read the key from stdin, never argv.
use galgame_manager_lib::backend::nextmoe_access;
use std::io::{self, BufRead};

fn main() {
    let mut key = String::new();
    if io::stdin().lock().read_line(&mut key).is_err() {
        eprintln!("无法读取密钥。");
        std::process::exit(1);
    }
    match nextmoe_access::configure(key.trim()) {
        Ok(status) => println!("{}", serde_json::to_string(&status).unwrap()),
        Err(error) => {
            eprintln!("NextMoe 配置失败：{}", error.1);
            std::process::exit(1);
        }
    }
}
