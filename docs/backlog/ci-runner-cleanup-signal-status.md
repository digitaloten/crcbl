# A signal to a runner's cleanup trap can exit 0

2026-12-28

A runner whose cleanup handler is registered for `EXIT INT TERM` and starts with
`local status=$?` exits 0 when SIGTERM or SIGINT arrives at a point where the
last command succeeded (reproduced with SIGTERM on `run-mtl-mesh-e2e.sh`, which
exited 0). `$?` is the status of whatever just finished, not the signal: during
a `wait` it can be 143 for SIGTERM instead, so the handler both loses a signal's
non-zero exit and reads an unrelated value.

Find affected handlers by searching for `rg -n 'trap [A-Za-z_]+ EXIT INT TERM'`
and reading each handler for `status=$?` followed by `exit "$status"`. That
covers the shared `tools/x11-display.sh` and `tools/run-sample-golden.sh` as
well as the runners that call them. Each trap should exit with the status the
signal calls for (143 for SIGTERM, 130 for SIGINT) while still running cleanup,
and keep the ordinary exit status when the shell exits on its own.
