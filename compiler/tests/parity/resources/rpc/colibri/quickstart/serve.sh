#!/bin/sh
# Start a second, independent RPC reader after Quickstart has initialized the
# local ledger. The original RPC remains the control and handles all setup.
set -eu
cfg=/opt/stellar/stellar-rpc/etc
grep -Fxq 'NETWORK_PASSPHRASE="Standalone Network ; February 2017"' "$cfg/stellar-rpc.cfg"
grep -Fxq 'ENABLE_SOROBAN_DIAGNOSTIC_EVENTS=true' "$cfg/stellar-captive-core.cfg"
dir=$(mktemp -d /tmp/rattle-preflight.XXXXXXXX)
mkdir "$dir/etc" "$dir/captive-core"
# No shared database, captive Core ports, or admin listener. The original
# validators, history archive and network passphrase are unchanged.
sed -e "s|/opt/stellar/stellar-rpc|$dir|g" -e 's/11826/11926/g' -e 's/11825/11925/g' \
  "$cfg/stellar-captive-core.cfg" >"$dir/etc/stellar-captive-core.cfg"
sed -e "s|/opt/stellar/stellar-rpc|$dir|g" -e 's/11826/11926/g' \
  -e 's/^ENDPOINT=.*/ENDPOINT="0.0.0.0:8004"/' -e 's/^ADMIN_ENDPOINT=.*/ADMIN_ENDPOINT=""/' \
  "$cfg/stellar-rpc.cfg" >"$dir/etc/stellar-rpc.cfg"
cd "$dir"
export RATTLE_RPC_PREFLIGHT_METRICS=1
exec /usr/local/bin/rattle-preflight-rpc --config-path="$dir/etc/stellar-rpc.cfg" \
    --stellar-captive-core-http-query-port=11928 \
    --preflight-enable-debug=true --preflight-worker-count=4
