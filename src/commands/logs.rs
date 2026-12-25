use crate::utils::output::Output;
use pank::logs;

pub const LEVELS: [&str; 6] = ["off", "error", "warn", "info", "debug", "trace"];

pub fn run() -> Output {
    match logs::directory() {
        Ok(directory) => {
            let file = directory.join(logs::FILE);
            let archives = logs::ARCHIVES;
            let size = logs::FILE_LIMIT;
            let levels = LEVELS.join("|");
            Output {
                success: true,
                text: format!(
                    "Location: {}\nRotation: {archives} archives of {size} bytes\nDetail: --log-level {levels}\n",
                    file.display()
                ),
            }
        }
        Err(error) => Output {
            success: false,
            text: format!("{error}\n"),
        },
    }
}
