use std::process::Stdio;

use color_eyre::{
    Section,
    eyre::{ContextCompat, WrapErr},
};
use tracing_indicatif::span_ext::IndicatifSpanExt;

use crate::posthog_tracking;

#[derive(Debug, Clone, interactive_clap::InteractiveClap)]
#[interactive_clap(input_context = near_cli_rs::GlobalContext)]
#[interactive_clap(output_context = NewContext)]
pub struct New {
    /// Enter a new folder name to create a skeleton contract with the same [package.name] inside:
    pub project_dir: near_cli_rs::types::path_buf::PathBuf,
}

#[derive(Debug, Clone)]
pub struct NewContext;

impl NewContext {
    #[tracing::instrument(
        target = "tracing_instrument",
        name = "Creating a new project:",
        skip_all
    )]
    pub fn from_previous_context(
        _previous_context: near_cli_rs::GlobalContext,
        scope: &<New as interactive_clap::ToInteractiveClapContextScope>::InteractiveClapContextScope,
    ) -> color_eyre::eyre::Result<Self> {
        tracing::Span::current().pb_set_message(&format!("'{}' ...", scope.project_dir));
        tracing::info!(target: "near_teach_me", "'{}' ...", scope.project_dir);

        let project_dir: &std::path::Path = scope.project_dir.as_ref();

        if project_dir.exists() {
            return Err(color_eyre::eyre::eyre!(
                "Destination `{}` already exists. Refusing to overwrite existing project.",
                project_dir.display()
            ));
        }

        let project_name = project_dir
            .file_name()
            .wrap_err("Could not extract project name from project path")?
            .to_str()
            .wrap_err("Project name has to be a valid UTF-8 string")?;

        const RESERVED_PACKAGE_NAMES: [&str; 5] = ["test", "core", "std", "alloc", "proc_macro"];

        if RESERVED_PACKAGE_NAMES.contains(&project_name) {
            return Err(color_eyre::eyre::eyre!(
                "the name `{}` cannot be used as a package name, it conflicts with Rust's standard library",
                project_name
            ));
        }

        for new_project_file in NEW_PROJECT_FILES {
            let new_file_path = project_dir.join(new_project_file.file_path);
            std::fs::create_dir_all(new_file_path.parent().wrap_err_with(|| {
                format!("Impossible to get parent for `{}`", new_file_path.display())
            })?)?;
            std::fs::write(
                &new_file_path,
                new_project_file
                    .content
                    .replace("cargo-near-new-project-name", project_name)
                    .replace(
                        "cargo-near-new-ci-tool-version-self",
                        env!("CARGO_PKG_VERSION"),
                    )
                    .replace(
                        "TEST_BASICS_ON_INCLUDE",
                        include_str!("./test_basics_on.rs.in"),
                    ),
            )
            .wrap_err_with(|| format!("Failed to write to file: {}", new_file_path.display()))?;
        }

        let _detached_thread_handle = std::thread::Builder::new()
            .spawn(posthog_tracking::track_usage)
            .unwrap();

        execute_git_commands(project_dir)?;

        tracing_indicatif::suspend_tracing_indicatif(|| {
            println!("New project is created at '{}'.\n", project_dir.display());
            println!("Now you can build, test, and deploy your project using cargo-near:");
            println!(" * `cargo near build`");
            println!(" * `cargo test`");
            println!(" * `cargo near deploy`");
            println!(
                "Your new project has preconfigured automations for CI and CD, just configure \
            `NEAR_CONTRACT_STAGING_*` and `NEAR_CONTRACT_PRODUCTION_*` variables and secrets \
            on GitHub to enable automatic deployment to staging and production. See more \
            details in `.github/workflow/*` files.\n"
            );
        });

        Ok(Self)
    }
}

#[tracing::instrument(target = "tracing_instrument", name = "Preparing project:", skip_all)]
fn execute_git_commands(project_dir: &std::path::Path) -> near_cli_rs::CliResult {
    tracing::Span::current().pb_set_message("Initializing Git repository ...");
    tracing::info!(target: "near_teach_me", parent: &tracing::Span::none(), "Command execution: `git init`");
    let child_result = std::process::Command::new("git")
        .arg("init")
        .current_dir(project_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let child = match child_result {
        Ok(child) => child,
        Err(io_err) if io_err.kind() == std::io::ErrorKind::NotFound => {
            return Err(io_err)
                .wrap_err("`git` executable isn't available")
                .note("Git from https://git-scm.com/ is required to be available in PATH")?;
        }
        Err(io_err) => {
            return Err(io_err)?;
        }
    };
    let output = child.wait_with_output()?;
    if !output.status.success() {
        println!("{}", String::from_utf8_lossy(&output.stderr));
        return Err(color_eyre::eyre::eyre!(
            "Failed to execute process: `git init`"
        ));
    }

    tracing::Span::current().pb_set_message("Resolving dependencies (`cargo update`) ...");
    tracing::info!(target: "near_teach_me", parent: &tracing::Span::none(), "Command execution: `cargo update`");
    let child = std::process::Command::new("cargo")
        .arg("update")
        .current_dir(project_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let output = child.wait_with_output()?;
    if !output.status.success() {
        println!("{}", String::from_utf8_lossy(&output.stderr));
        return Err(color_eyre::eyre::eyre!(
            "Failed to execute process: `cargo update`"
        ));
    }

    tracing::Span::current().pb_set_message("Staging project files ...");
    tracing::info!(target: "near_teach_me", parent: &tracing::Span::none(), "Command execution: `git add -A`");
    let status = std::process::Command::new("git")
        .arg("add")
        .arg("-A")
        .current_dir(project_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !status.success() {
        return Err(color_eyre::eyre::eyre!(
            "Failed to execute process: `git add -A`"
        ));
    }

    // `--author` only sets the author. Git still needs a committer identity, so
    // fall back to the same synthetic identity when the user has none configured.
    let identity_args = identity_args(git_command(project_dir));
    let commit_command = format!(
        "git {}commit -m init --author=\"{GIT_IDENTITY_NAME} <{GIT_IDENTITY_EMAIL}>\"",
        identity_args
            .iter()
            .map(|arg| format!("{arg} "))
            .collect::<String>(),
    );

    tracing::info!(target: "near_teach_me", parent: &tracing::Span::none(), "Command execution: `{commit_command}`");
    tracing::Span::current().pb_set_message("Creating initial git commit ...");
    let status = (|| -> std::io::Result<std::process::ExitStatus> {
        let mut child = initial_commit_command(git_command(project_dir), &identity_args)
            .stdin(Stdio::inherit())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()?;
        let started = std::time::Instant::now();
        let mut hint_shown = false;
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            if !hint_shown && started.elapsed() >= std::time::Duration::from_secs(10) {
                tracing::Span::current().pb_set_message(
                    "Waiting for git commit — check your signing prompt or security key",
                );
                hint_shown = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    })();
    let retry = format!(
        "Project files were created at '{}'. From that directory, retry the initial commit with:\n  {commit_command}",
        project_dir.display(),
    );
    let status = status
        .wrap_err("Failed to execute the initial Git commit")
        .note(retry.clone())?;
    if !status.success() {
        return Err(color_eyre::eyre::eyre!(
            "Failed to create the initial Git commit ({status})"
        ))
        .note(retry);
    }

    Ok(())
}

const GIT_IDENTITY_NAME: &str = "nearprotocol-ci";
const GIT_IDENTITY_EMAIL: &str = "nearprotocol-ci@near.org";

fn git_command(project_dir: &std::path::Path) -> std::process::Command {
    let mut git = std::process::Command::new("git");
    git.current_dir(project_dir);
    git
}

/// Returns `true` if Git can resolve a committer identity,
/// i.e. `git commit` would not fail with "Committer identity unknown".
fn has_git_committer_identity(mut git: std::process::Command) -> bool {
    git.arg("var")
        .arg("GIT_COMMITTER_IDENT")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// `-c` arguments that supply a committer identity when Git has none configured.
fn identity_args(git: std::process::Command) -> Vec<String> {
    if has_git_committer_identity(git) {
        vec![]
    } else {
        vec![
            "-c".to_string(),
            format!("user.name={GIT_IDENTITY_NAME}"),
            "-c".to_string(),
            format!("user.email={GIT_IDENTITY_EMAIL}"),
        ]
    }
}

fn initial_commit_command(
    mut git: std::process::Command,
    identity_args: &[String],
) -> std::process::Command {
    git.args(identity_args)
        .arg("commit")
        .arg("-m")
        .arg("init")
        .arg(format!(
            "--author={GIT_IDENTITY_NAME} <{GIT_IDENTITY_EMAIL}>"
        ));
    git
}

struct NewProjectFile {
    file_path: &'static str,
    content: &'static str,
}

const NEW_PROJECT_FILES: &[NewProjectFile] = &[
    NewProjectFile {
        file_path: ".github/workflows/deploy-production.yml",
        content: include_str!("new-project-template/.github/workflows/deploy-production.yml"),
    },
    NewProjectFile {
        file_path: ".github/workflows/deploy-staging.yml",
        content: include_str!("new-project-template/.github/workflows/deploy-staging.yml"),
    },
    NewProjectFile {
        file_path: ".github/workflows/test.yml",
        content: include_str!("new-project-template/.github/workflows/test.yml"),
    },
    NewProjectFile {
        file_path: ".github/workflows/undeploy-staging.yml",
        content: include_str!("new-project-template/.github/workflows/undeploy-staging.yml"),
    },
    NewProjectFile {
        file_path: "src/lib.rs",
        content: include_str!("new-project-template/src/lib.rs"),
    },
    NewProjectFile {
        file_path: "tests/test_basics.rs",
        content: include_str!("new-project-template/tests/test_basics.rs"),
    },
    NewProjectFile {
        file_path: ".gitignore",
        content: include_str!("new-project-template/.gitignore"),
    },
    NewProjectFile {
        file_path: "Cargo.toml",
        content: include_str!("new-project-template/Cargo.template.toml"),
    },
    NewProjectFile {
        file_path: "README.md",
        content: include_str!("new-project-template/README.md"),
    },
    NewProjectFile {
        file_path: "rust-toolchain.toml",
        content: include_str!("new-project-template/rust-toolchain.toml"),
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    /// A `git` command running in `repo` that ignores the user's and system's
    /// Git config and identity environment variables.
    fn isolated_git(repo: &std::path::Path, home: &std::path::Path) -> std::process::Command {
        let mut git = git_command(repo);
        git.env("HOME", home)
            .env("GIT_CONFIG_GLOBAL", home.join(".gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_AUTHOR_NAME")
            .env_remove("GIT_AUTHOR_EMAIL")
            .env_remove("GIT_COMMITTER_NAME")
            .env_remove("GIT_COMMITTER_EMAIL")
            .env_remove("EMAIL")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        git
    }

    fn run(mut git: std::process::Command, args: &[&str]) {
        assert!(git.args(args).status().unwrap().success(), "git {args:?}");
    }

    /// A fresh repo with one staged file, where Git may not guess an identity
    /// from the hostname (`user.useConfigOnly`).
    fn staged_repo() -> (tempfile::TempDir, tempfile::TempDir) {
        let repo = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join(".gitconfig"), "").unwrap();
        run(isolated_git(repo.path(), home.path()), &["init"]);
        run(
            isolated_git(repo.path(), home.path()),
            &["config", "user.useConfigOnly", "true"],
        );
        // Signing could prompt or fail in the isolated environment.
        run(
            isolated_git(repo.path(), home.path()),
            &["config", "commit.gpgSign", "false"],
        );
        std::fs::write(repo.path().join("file"), "").unwrap();
        run(isolated_git(repo.path(), home.path()), &["add", "-A"]);
        (repo, home)
    }

    fn head_committer(repo: &std::path::Path, home: &std::path::Path) -> String {
        let output = isolated_git(repo, home)
            .args(["log", "-1", "--format=%cn <%ce>"])
            .stdout(Stdio::piped())
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }

    #[test]
    fn initial_commit_falls_back_to_identity_when_none_configured() {
        let (repo, home) = staged_repo();
        let git = || isolated_git(repo.path(), home.path());

        assert!(!has_git_committer_identity(git()));
        let identity_args = identity_args(git());
        assert!(!identity_args.is_empty());

        let status = initial_commit_command(git(), &identity_args)
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            head_committer(repo.path(), home.path()),
            format!("{GIT_IDENTITY_NAME} <{GIT_IDENTITY_EMAIL}>")
        );
    }

    #[test]
    fn initial_commit_keeps_configured_identity() {
        let (repo, home) = staged_repo();
        let git = || isolated_git(repo.path(), home.path());
        run(git(), &["config", "user.name", "Jane Doe"]);
        run(git(), &["config", "user.email", "jane@example.com"]);

        assert!(has_git_committer_identity(git()));
        let identity_args = identity_args(git());
        assert!(identity_args.is_empty());

        let status = initial_commit_command(git(), &identity_args)
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            head_committer(repo.path(), home.path()),
            "Jane Doe <jane@example.com>"
        );
    }
}
