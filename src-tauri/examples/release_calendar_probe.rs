//! Opt-in public VNDB probe in a disposable library, never the user's database.
use galgame_manager_lib::backend::{self, release_calendar, Backend};
fn main() {
    let root = std::env::temp_dir().join(format!("neko-calendar-probe-{}", backend::id()));
    let result = (|| -> backend::Result<()> {
        let b = Backend::open(root.clone())?;
        let date = chrono::Local::now().date_naive().to_string();
        let response = release_calendar::get(
            &b,
            release_calendar::Request {
                start_date: date.clone(),
                cache_only: false,
            },
        )?;
        println!("{}", serde_json::to_string(&response).unwrap());
        let cached = release_calendar::get(
            &b,
            release_calendar::Request {
                start_date: date,
                cache_only: true,
            },
        )?;
        assert_eq!(response.items.len(), cached.items.len());
        assert!(!cached.stale && cached.fetched_at.is_some());
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(root);
    if let Err(error) = result {
        eprintln!("{}", error.1);
        std::process::exit(1);
    }
}
