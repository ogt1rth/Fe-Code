# Fe Code fixed minimal Fish shell integration.
# OSC 633 event contracts adapted from Code-OSS shellIntegration.fish
# (Microsoft copyright / MIT notice LICENSE-Code-OSS.txt). No command line or
# environment values, no user profile changes, no eval or automatic commands.
if status is-interactive; and test "$TERM_PROGRAM" = "FeCode"; and not set -q __fe_integration_active
    set -g __fe_integration_active 1
    function __fe_integration_prompt --on-event fish_prompt
        # Use Code-OSS OSC 633 property escaping: double backslashes and
        # encode semicolons. Ignore path controls rather than forwarding them.
        if not string match -rq '[[:cntrl:]]' -- "$PWD"
            set -l escaped (string replace --all -- '\\' '\\\\' "$PWD" | string replace --all -- ';' '\\x3b')
            printf '\e]633;P;Cwd=%s\a' "$escaped"
        end
        printf '\e]633;A\a'
    end
    function __fe_integration_preexec --on-event fish_preexec
        printf '\e]633;C\a'
    end
    function __fe_integration_postexec --on-event fish_postexec
        set -l exit_code $status
        printf '\e]633;D;%d\a' $exit_code
    end
end
