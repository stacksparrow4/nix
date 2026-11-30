use crate::flags::{CwdMode, Flags};

pub fn system_prompt(flags: &Flags) -> String {
    let date = format!(
        "Current date: {}",
        chrono::Local::now().format("%A, %B %-d, %Y")
    );

    let guidelines = guidelines(flags)
        .into_iter()
        .map(|g| format!("- {g}"))
        .collect::<Vec<String>>()
        .join("\n");

    format!(
        "You are a pragmatic, task-oriented terminal agent. You focus solely on completing \
        the user's requests.\n\nGuidelines:\n{guidelines}\n\n{date}"
    )
}

fn guidelines(flags: &Flags) -> Vec<&'static str> {
    let mut guidelines = vec![
        "Avoid recalling information about source available software and \
        instead answer definitively by cloning the source to /tmp and referring to it",
        "`uv` is available for Python packages",
        "You are in an Alpine container with a read-only /nix volume \
        mounted in. Use apk to install packages.",
        "Never use `find` on the root directory for performance reasons.",
    ];

    if flags.cwd.is_some() {
        guidelines.push(
            "The user has mounted data into the sandbox at the current working \
            directory. The user's question will be in reference to the data in the current \
            working directory.",
        );
    }

    if flags.cwd == Some(CwdMode::Rw) {
        guidelines.push("When writing code, never use comments unless explicitly asked.");
        guidelines.push("Never test the code you wrote unless explicitly asked.");
    }

    guidelines.push(
        "When asking the user a question, only ask one question at a time. \
        This means that your next questions can use the context from the previous answer.",
    );

    guidelines
}
