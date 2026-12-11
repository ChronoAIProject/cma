#!/bin/sh
# Pack the verified provider and its generated home seed apart from the stable
# tools. Both final images assemble these trees at their original paths.
set -eu
cd /payload
package=usr/local/lib/node_modules/@openai
native=$(readlink usr/local/bin/codex-native)
case "$native" in
    /"$package"/codex/node_modules/@openai/codex-linux-*/vendor/*/bin/codex) ;;
    *) echo "Unexpected Codex native location" >&2; exit 1 ;;
esac
native=${native#/}
test -f "$native"
mkdir /provider-native /provider-support
cp -a --parents "$native" /provider-native/
rm "$native"
set -- "$package" usr/local/share/cma-agent-home-template etc/codex
cp -a --parents "$@" /provider-support/
rm -r "$@"
find /payload /provider-support /provider-native -exec touch -h -d '@0' '{}' +
