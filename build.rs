use std::ffi::OsString;
use std::process::Command;

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("{program} {arguments}: {reason}")]
    Command {
        program: String,
        arguments: String,
        reason: String,
    },
    #[error("REVISION is not valid UTF-8")]
    InvalidRevision,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("Cargo output directory unavailable")]
    MissingOutput,
    #[error("Invalid provider registration: {0}")]
    Provider(String),
    #[error(transparent)]
    Utf8(#[from] std::string::FromUtf8Error),
}

type BuildResult<T> = Result<T, Error>;

struct Revision {
    value: String,
    watched_paths: Vec<String>,
}

fn run(program: &str, args: &[&str]) -> BuildResult<String> {
    let output = Command::new(program).args(args).output()?;
    if !output.status.success() {
        let stderr = String::from_utf8(output.stderr)?;
        return Err(Error::Command {
            program: program.to_owned(),
            arguments: args.join(" "),
            reason: stderr.trim().to_owned(),
        });
    }
    let stdout = String::from_utf8(output.stdout)?;
    let trimmed = stdout.trim().to_string();
    Ok(trimmed)
}

fn git(args: &[&str]) -> BuildResult<String> {
    run("git", args)
}

fn git_head_paths() -> BuildResult<Vec<String>> {
    let head_path = git(&["rev-parse", "--git-path", "HEAD"])?;
    let reference = git(&["rev-parse", "--symbolic-full-name", "HEAD"])?;
    let reference_path = git(&["rev-parse", "--git-path", &reference])?;
    Ok(vec![head_path, reference_path])
}

fn git_revision() -> BuildResult<Revision> {
    let value = git(&["rev-parse", "--short", "HEAD"])?;
    let watched_paths = git_head_paths()?;
    Ok(Revision {
        value,
        watched_paths,
    })
}

fn env_revision(raw: OsString) -> BuildResult<Revision> {
    let Ok(value) = raw.into_string() else {
        return Err(Error::InvalidRevision);
    };
    Ok(Revision {
        value,
        watched_paths: Vec::new(),
    })
}

fn revision() -> BuildResult<Revision> {
    match std::env::var_os("REVISION") {
        Some(raw) => env_revision(raw),
        None => git_revision(),
    }
}

fn build_time() -> BuildResult<String> {
    run("date", &["-u", "+%Y-%m-%d %H:%M:%S UTC"])
}

fn bundle_providers() -> BuildResult<()> {
    let manifest = std::fs::read_to_string("extensions/providers")?;
    if manifest.is_empty() {
        let error = Error::Provider(manifest);
        return Err(error);
    }
    let mut files = std::collections::BTreeMap::new();
    for line in manifest.lines() {
        let fields = line.split_whitespace().collect::<Vec<_>>();
        let Some((owner, handlers)) = fields.split_first() else {
            let entry = line.to_owned();
            let error = Error::Provider(entry);
            return Err(error);
        };
        let valid = fields.iter().all(|field| {
            field
                .bytes()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == b'_')
        });
        if !valid || owner.contains('_') {
            let entry = line.to_owned();
            let error = Error::Provider(entry);
            return Err(error);
        }
        let provider = format!("providers/{owner}.gleam");
        let modules = handlers
            .iter()
            .map(|name| format!("providers/{owner}/{name}.gleam"));
        for file in std::iter::once(provider).chain(modules) {
            let path = format!("extensions/src/{file}");
            let source = std::fs::read_to_string(path)?;
            if source.contains('\0') || files.insert(file, source).is_some() {
                let entry = line.to_owned();
                let error = Error::Provider(entry);
                return Err(error);
            }
        }
    }
    let out =
        std::env::var_os("OUT_DIR").ok_or_else(|| std::io::Error::other("Missing OUT_DIR"))?;
    let path = std::path::PathBuf::from(out).join("providers.bundle");
    let data = files
        .into_iter()
        .flat_map(<[String; 2]>::from)
        .collect::<Vec<_>>()
        .join("\0");
    std::fs::write(path, data)?;
    Ok(())
}

fn provider_sources() -> BuildResult<std::path::PathBuf> {
    let root = std::path::Path::new("extensions/src/providers");
    let mut sources = std::collections::BTreeMap::new();
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let directory = entry.path();
        if !directory.is_dir() {
            continue;
        }
        let name = entry.file_name();
        for file in ["catalog.gleam", "commands.gleam"] {
            let path = directory.join(file);
            if path.try_exists()? {
                let code = std::fs::read_to_string(path)?;
                let key = format!("providers/{}/{file}", name.display());
                sources.insert(key, code);
            }
        }
    }
    let data = sources
        .into_iter()
        .flat_map(<[String; 2]>::from)
        .collect::<Vec<_>>()
        .join("\0");
    let out = std::env::var_os("OUT_DIR").ok_or(Error::MissingOutput)?;
    let file = std::path::PathBuf::from(out).join("providers");
    std::fs::write(&file, data)?;
    Ok(file)
}

fn main() -> BuildResult<()> {
    println!("cargo:rerun-if-changed=extensions/providers");
    println!("cargo:rerun-if-changed=extensions/src/providers");
    bundle_providers()?;
    let bundle = provider_sources()?;
    println!("cargo:rustc-env=PROVIDER_SOURCES={}", bundle.display());
    let build_time = build_time()?;
    let revision = revision()?;

    println!("cargo:rustc-env=BUILD_TIME={build_time}");
    println!("cargo:rustc-env=REVISION={}", revision.value);
    println!("cargo:rerun-if-env-changed=REVISION");
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=Cargo.lock");
    revision
        .watched_paths
        .iter()
        .for_each(|path| println!("cargo:rerun-if-changed={path}"));

    Ok(())
}
