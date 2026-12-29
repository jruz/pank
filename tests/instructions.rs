use pank::instructions;
use tokio::fs;

#[tokio::test]
async fn picks_one_nonblank_file_per_level_in_order() {
    let binary = env!("CARGO_BIN_EXE_pank").as_ref();
    let session = pank::handoff::session(binary);
    drop(session);
    let base = std::env::temp_dir().join(format!("pank-instructions-{}", std::process::id()));
    let home = base.join("home");
    let codex = base.join("custom-codex");
    let cwd = home.join("work/repo/src");
    let policy = home.join("instructions.gleam");
    let global = codex.join("AGENTS.override.md");
    let parent = home.join("work/AGENTS.md");
    let project = home.join("work/repo/.pank/AGENTS.md");
    let nested = cwd.join(".codex/AGENTS.md");
    for path in [&global, &parent, &project, &nested] {
        let directory = path.parent().expect("directory");
        fs::create_dir_all(directory).await.expect("mkdir");
        fs::write(path, "selected").await.expect("rule");
    }
    let ignored = cwd.join("AGENTS.md");
    fs::write(&ignored, "ignored").await.expect("root fallback");
    let blank = project.with_file_name("AGENTS.override.md");
    fs::write(&blank, " \n").await.expect("blank");
    let variable = |name: &str| {
        assert_eq!(name, "CODEX_HOME");
        let root = codex.clone();
        Some(root)
    };
    let load = || instructions::discover(instructions::Scope::All, &home, variable, &cwd, &policy);
    let snapshot = load().await.expect("discover");
    assert_eq!(snapshot.files, [global, parent, project, nested]);
    assert!(!snapshot.prompt.contains("ignored"));
    fs::write(
        &policy,
        "import pank/instructions as i
pub fn order() -> i.Order { i.Order([\"codex\"], [\"root\"]) }
pub fn skills(_: List(i.Skill), _: List(String)) -> List(i.SelectedSkill) { [] }",
    )
    .await
    .expect("policy");
    let custom = load().await.expect("custom search order");
    assert_eq!(custom.files.last(), Some(&ignored));
    let large = "x".repeat(0x0001_0001);
    fs::write(ignored, &large)
        .await
        .expect("large instructions");
    let loaded = load().await.expect("load large instructions");
    assert!(loaded.prompt.ends_with(&large));
    fs::remove_dir_all(base).await.expect("cleanup");
}
