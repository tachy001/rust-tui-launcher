use anyhow::{bail, Result};

const COMMANDS: &[&str] = &[
    "list",
    "remote",
    "install",
    "repair",
    "fabric",
    "quilt",
    "forge",
    "neoforge",
    "optifine",
    "launch",
    "show",
    "diagnose",
    "world",
    "servers",
    "java",
    "java-install",
    "import",
    "export",
    "export-script",
    "instance",
    "cache",
    "doctor",
    "mods",
    "resourcepacks",
    "shaderpacks",
    "schematics",
    "screenshots",
    "account",
    "completions",
    "update-check",
    "ping-sources",
    "news",
    "mcp",
];

pub fn generate(shell: &str) -> Result<String> {
    let cmds = COMMANDS.join(" ");
    match shell.to_ascii_lowercase().as_str() {
        "bash" => Ok(format!(
            "_tui_launcher() {{\n  local cur=${{COMP_WORDS[COMP_CWORD]}}\n  if [[ $COMP_CWORD -eq 1 ]]; then\n    COMPREPLY=( $(compgen -W \"{cmds}\" -- \"$cur\") )\n  fi\n}}\ncomplete -F _tui_launcher tui-launcher\n"
        )),
        "zsh" => Ok(format!(
            "#compdef tui-launcher\n_tui_launcher() {{\n  local -a commands\n  commands=({cmds})\n  _describe 'command' commands\n}}\ncompdef _tui_launcher tui-launcher\n"
        )),
        "fish" => {
            let mut out = String::new();
            for c in COMMANDS {
                out.push_str(&format!(
                    "complete -c tui-launcher -f -n '__fish_use_subcommand' -a '{c}'\n"
                ));
            }
            Ok(out)
        }
        "powershell" | "pwsh" => Ok(format!(
            "Register-ArgumentCompleter -Native -CommandName tui-launcher -ScriptBlock {{\n  param($wordToComplete, $commandAst, $cursorPosition)\n  @('{list}') | Where-Object {{ $_ -like \"$wordToComplete*\" }} | ForEach-Object {{ [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }}\n}}\n",
            list = COMMANDS.join("','")
        )),
        _ => bail!("不支持的 Shell：{shell}（支持 bash / zsh / fish / powershell）"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_completions_for_all_shells() {
        for sh in ["bash", "zsh", "fish", "powershell"] {
            let script = generate(sh).unwrap();
            assert!(script.contains("tui-launcher"));
            assert!(script.contains("launch"));
        }
        assert!(generate("cmd").is_err());
    }
}
