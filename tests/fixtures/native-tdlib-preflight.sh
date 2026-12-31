#!/bin/sh
# Run an explicitly selected and trusted TDLib build without a Telegram session.
set -eu

usage() {
    echo "Usage: sh $0 /absolute/path/to/syntragram [/absolute/path/to/libtdjson.so]" >&2
    exit 2
}

case "$#" in 1|2) ;; *) usage ;; esac
case "$1" in /*) ;; *) usage ;; esac
[ -f "$1" ] && [ -x "$1" ] || usage
if [ "$#" -eq 2 ]; then
    case "$2" in /*) ;; *) usage ;; esac
    [ -f "$2" ] || usage
fi
if ! command -v unshare >/dev/null 2>&1; then
    echo "Install util-linux and use a Linux host that permits an isolated network namespace." >&2
    exit 2
fi

parent_namespace=$(readlink /proc/self/ns/net)
[ -n "$parent_namespace" ] || exit 2
exec unshare --user --map-root-user --net -- sh -eu -c '
    isolated_namespace=$(readlink /proc/self/ns/net)
    if [ -z "$isolated_namespace" ] || [ "$isolated_namespace" = "$1" ]; then
        echo "Could not confirm a separate network namespace." >&2
        exit 2
    fi
    unset SYNTRAGRAM_API_ID SYNTRAGRAM_API_HASH SYNTRAGRAM_TEST_API_ID SYNTRAGRAM_TEST_API_HASH
    # The one-argument check must select the bundle even in a configured launch shell.
    # A different trusted binary can be supplied as the explicit second argument.
    unset SYNTRAGRAM_TDJSON
    shift
    app=$1
    shift
    exec "$app" --preflight-tdlib "$@"
' syntragram-tdlib-preflight "$parent_namespace" "$@"
