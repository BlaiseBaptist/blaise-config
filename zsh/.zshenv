[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
export TERMINAL=foot

# ~/.local/bin and /usr/local/bin for non-interactive shells too (t3 and nvidia-smi wrappers live here).
export PATH="$HOME/.local/bin:/usr/local/bin:$PATH"
typeset -U path

if [[ -z "$SSH_AUTH_SOCK" ]]; then
  export SSH_AUTH_SOCK="$HOME/.bitwarden-ssh-agent.sock"
fi
