[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
export TERMINAL=foot

# ~/.local/bin and /usr/local/bin for non-interactive shells too (t3 and nvidia-smi wrappers live here).
export PATH="$HOME/.local/bin:/usr/local/bin:$PATH"
typeset -U path

if [[ -z "$SSH_AUTH_SOCK" ]]; then
  export SSH_AUTH_SOCK="$HOME/.bitwarden-ssh-agent.sock"
fi

# Claude only: pass an unmatched glob through, as bash does, instead of failing.
if [[ -n $CLAUDECODE ]]; then setopt NO_NOMATCH; fi

# Agents get their own hidden screen, not the live desktop: `agent-screen help`.
if [[ -n ${CLAUDE_CODE_SESSION_ID:-$CODEX_THREAD_ID} && -z $AGENT_SCREEN_LIVE && -x $HOME/.local/bin/agent-screen ]]; then
  () {
    local id=${${CLAUDE_CODE_SESSION_ID:-$CODEX_THREAD_ID}##*-}
    local dir=/run/user/$UID/agent-screen/$id
    # Not again in a child shell, which can have its own DISPLAY. But Codex restores the live
    # values from its shell snapshot and then starts a second zsh.
    if [[ $AGENT_SCREEN_ID != $id || $WAYLAND_DISPLAY != $dir/wayland-1 ]]; then
      export AGENT_SCREEN_ID=$id WAYLAND_DISPLAY=$dir/wayland-1 SWAYSOCK=$dir/sway.sock
      export YDOTOOL_SOCKET=$dir/use-agent-screen-instead # ydotool moves the real mouse
      unset DISPLAY
      [[ -r $dir/display ]] && export DISPLAY=$(<$dir/display)
    fi
    [[ -e $dir/last-used ]] && : >| $dir/last-used
  }
fi
