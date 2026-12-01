use crate::install::shell_quote;
use anyhow::{bail, Result};

const FISH: &str = r#"if set -q HC_TERMINAL_ID
    function __hc_resume_postexec --on-event fish_postexec
        set -l hc_resume_status $status
        # A stopped job (Ctrl+Z) has not exited; settle once it ends. `jobs`
        # translates its state column, so read it in the C locale, and match
        # that column (after job, group and, in older fish, CPU), not the command.
        begin
            set -l LC_ALL C
            builtin jobs 2>/dev/null | string match -qr '^\d+\t\d+\t([^\t]*\t)?stopped\t'
        end; and return
        command @LAUNCHER@ settle --status $hc_resume_status >/dev/null 2>&1
    end
@CODEX@end
"#;
const FISH_CODEX: &str = r#"    if not functions -q codex
        function codex --wraps codex --description 'Codex without the shared daemon inside hc'
            if contains -- --no-daemon $argv; or string match -q -- '--remote*' $argv
                command codex $argv
            else
                command codex --no-daemon $argv
            end
        end
    end
"#;
const ZSH: &str = r#"if [[ -n ${HC_TERMINAL_ID-} ]]; then
  zmodload zsh/parameter 2>/dev/null
  __hc_resume_precmd() {
    local hc_resume_status=$?
    # A stopped job (Ctrl+Z) has not exited; settle once it ends. `$(jobs)`
    # runs in a subshell, which not every zsh gives the job table.
    [[ -z ${(M)jobstates:#suspended:*} ]] && command @LAUNCHER@ settle --status $hc_resume_status >/dev/null 2>&1
    return $hc_resume_status
  }
  if (( ${precmd_functions[(Ie)__hc_resume_precmd]:-0} == 0 )); then
    precmd_functions=(__hc_resume_precmd $precmd_functions)
  fi
@CODEX@fi
"#;
const ZSH_CODEX: &str = r#"  if (( ! ${+functions[codex]} && ! ${+aliases[codex]} )); then
    codex() {
      case " $* " in
        *" --no-daemon "*|*" --remote"*) command codex "$@" ;;
        *) command codex --no-daemon "$@" ;;
      esac
    }
  fi
"#;
const BASH: &str = r#"if [[ -n ${HC_TERMINAL_ID-} ]]; then
  # Another hook placed before this one could replace $? with 0, so this hook
  # moves itself back to the front at every prompt.
  __hc_resume_first() {
    if [[ $(declare -p PROMPT_COMMAND 2>/dev/null) == "declare -a"* ]]; then
      [[ ${PROMPT_COMMAND[0]-} == __hc_resume_prompt ]] && return
      local hc_resume_rest=() hc_resume_item
      for hc_resume_item in "${PROMPT_COMMAND[@]}"; do
        [[ $hc_resume_item == __hc_resume_prompt ]] || hc_resume_rest+=("$hc_resume_item")
      done
      PROMPT_COMMAND=(__hc_resume_prompt "${hc_resume_rest[@]}")
    else
      [[ ${PROMPT_COMMAND-} == __hc_resume_prompt\;* || ${PROMPT_COMMAND-} == __hc_resume_prompt ]] && return
      local hc_resume_rest=${PROMPT_COMMAND-}
      hc_resume_rest=${hc_resume_rest//__hc_resume_prompt;/}
      hc_resume_rest=${hc_resume_rest//;__hc_resume_prompt/}
      [[ $hc_resume_rest == __hc_resume_prompt ]] && hc_resume_rest=
      PROMPT_COMMAND="__hc_resume_prompt${hc_resume_rest:+;$hc_resume_rest}"
    fi
  }
  __hc_resume_prompt() {
    local hc_resume_status=$?
    # A stopped job (Ctrl+Z) has not exited; settle once it ends.
    [[ -z $(jobs -s) ]] && command @LAUNCHER@ settle --status "$hc_resume_status" >/dev/null 2>&1
    __hc_resume_first
    return "$hc_resume_status"
  }
  __hc_resume_first
@CODEX@fi
"#;
const BASH_CODEX: &str = r#"  if [[ $(type -t codex) != alias && $(type -t codex) != function ]]; then
    # bash 3.2 expands a user's `codex` alias in `codex() {` while parsing,
    # even inside this skipped branch; after `function` it does not.
    function codex {
      case " $* " in
        *" --no-daemon "*|*" --remote"*) command codex "$@" ;;
        *) command codex --no-daemon "$@" ;;
      esac
    }
  fi
"#;

/// Shell code for `hc-resume init <shell>`. It does nothing outside hc and
/// never replaces a user-defined `codex` function or alias.
pub fn script(shell: &str, launcher: &str, codex: bool) -> Result<String> {
    let (body, codex_body) = match shell {
        "fish" => (FISH, FISH_CODEX),
        "zsh" => (ZSH, ZSH_CODEX),
        "bash" => (BASH, BASH_CODEX),
        other => bail!("unsupported shell: {other} (supported: fish, zsh, bash)"),
    };
    if launcher.contains(['\n', '\r']) {
        bail!("newlines are not allowed in the launcher path");
    }
    Ok(body
        .replace("@LAUNCHER@", &shell_quote(launcher))
        .replace("@CODEX@", if codex { codex_body } else { "" }))
}
