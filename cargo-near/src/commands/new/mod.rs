use std::process::Stdio;

use color_eyre::{
    Section,
    eyre::{ContextCompat, WrapErr},
};
use tracing_indicatif::span_ext::IndicatifSpanExt;
use unicode_xid::UnicodeXID;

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

        validate_package_name(project_name)?;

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

/// Applies Cargo's package name rule before any file is written. Otherwise the
/// invalid name is only caught by `cargo update`, after the project directory
/// has been created.
fn validate_package_name(name: &str) -> color_eyre::eyre::Result<()> {
    let invalid_character = |ch: char, reason: &str| {
        color_eyre::eyre::eyre!("invalid character `{ch}` in package name: `{name}`, {reason}")
    };
    let mut chars = name.chars();
    if let Some(first) = chars.next() {
        if first.is_ascii_digit() {
            return Err(invalid_character(
                first,
                "the name cannot start with a digit",
            ));
        }
        if !(first.is_xid_start() || first == '_') {
            return Err(invalid_character(
                first,
                "the first character must be a Unicode XID start character (most letters or `_`)",
            ));
        }
    }
    if let Some(ch) = chars.find(|&ch| !(ch.is_xid_continue() || ch == '-')) {
        return Err(invalid_character(
            ch,
            "characters must be Unicode XID characters (numbers, `-`, `_`, or most letters)",
        ));
    }
    Ok(())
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

    tracing::info!(target: "near_teach_me", parent: &tracing::Span::none(), "Command execution: `git commit -m init --author='nearprotocol-ci <nearprotocol-ci@near.org>'`");
    tracing::Span::current().pb_set_message("Creating initial git commit ...");
    let status = (|| -> std::io::Result<std::process::ExitStatus> {
        let mut child = std::process::Command::new("git")
            .arg("commit")
            .arg("-m")
            .arg("init")
            .arg("--author=nearprotocol-ci <nearprotocol-ci@near.org>")
            .current_dir(project_dir)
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
        "Project files were created at '{}'. From that directory, retry the initial commit with:\n  git commit -m init --author=\"nearprotocol-ci <nearprotocol-ci@near.org>\"",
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
    use super::validate_package_name;

    #[test]
    fn accepts_valid_package_names() {
        for name in [
            "my-contract",
            "my_contract",
            "_contract",
            "contract1",
            "合約",
            "cafe\u{301}",
        ] {
            assert!(
                validate_package_name(name).is_ok(),
                "{name} should be accepted"
            );
        }
    }

    #[test]
    fn rejects_invalid_package_names() {
        for name in ["my.contract", "my contract", "1contract", "-contract"] {
            assert!(
                validate_package_name(name).is_err(),
                "{name} should be rejected"
            );
        }
    }
}
