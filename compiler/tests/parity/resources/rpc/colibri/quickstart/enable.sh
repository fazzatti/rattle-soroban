#!/bin/sh
# Run from the root of a disposable checkout of Stellar RPC v30.0.1.
# Only change the successful worker's response encoder.
set -eu
src=$(dirname "$0")
dest=cmd/stellar-rpc/internal/preflight
echo "b489eed6a3872a0dbf24a371d866626ca427a7198b60ae4222bb063ea7121bd1  $dest/worker.go" | sha256sum -c -
test ! -e "$dest/measurements.go"
test ! -e "$dest/measurements_test.go"
cp "$src"/measurements*.go "$dest"
sed -i 's/encoded, err = EncodeResponse(formatted)/encoded, err = encodeWithMeters(cfg, preflight, formatted)/' "$dest/worker.go"
test "$(grep -Fc 'encoded, err = encodeWithMeters(cfg, preflight, formatted)' "$dest/worker.go")" = 1
