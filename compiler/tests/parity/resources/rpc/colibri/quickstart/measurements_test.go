package preflight

import (
	"bytes"
	"encoding/json"
	"reflect"
	"testing"

	protocol "github.com/stellar/go-stellar-sdk/protocols/rpc"
)

func TestStandaloneReplyMeters(t *testing.T) {
	cfg := workerConfig{NetworkPassphrase: "Standalone Network ; February 2017", EnableDebug: true}
	p := Preflight{Result: []byte{0, 0, 0, 1}, CPUInstructions: 72533, MemoryBytes: 180011}
	reply := protocol.SimulateTransactionResponse{LatestLedger: 77, MinResourceFee: 93,
		EventsXDR: []string{"event"}, TransactionDataXDR: "transaction"}
	original := func(c workerConfig, pf Preflight, r protocol.SimulateTransactionResponse) {
		t.Helper()
		got, err := encodeWithMeters(c, pf, r)
		want, stdErr := EncodeResponse(r)
		if err != nil || stdErr != nil || !bytes.Equal(got.JSON(), want.JSON()) || got.Failed() != want.Failed() {
			t.Fatalf("unexpected change to ordinary response: %s, %v", got.JSON(), err)
		}
	}
	t.Setenv("RATTLE_RPC_PREFLIGHT_METRICS", "")
	original(cfg, p, reply)
	t.Setenv("RATTLE_RPC_PREFLIGHT_METRICS", "1")
	original(workerConfig{EnableDebug: true, NetworkPassphrase: "Test SDF Network ; September 2015"}, p, reply)
	original(workerConfig{NetworkPassphrase: cfg.NetworkPassphrase}, p, reply)
	original(cfg, Preflight{}, reply)
	original(cfg, p, protocol.SimulateTransactionResponse{Error: "failed"})

	for _, format := range []string{"base64", "json"} {
		if format == "json" {
			reply.EventsXDR = nil
			reply.TransactionDataXDR = ""
			reply.TransactionDataJSON = json.RawMessage(`{"resources":{"instructions":122533}}`)
		}
		got, err := encodeWithMeters(cfg, p, reply)
		if err != nil || got.Failed() {
			t.Fatalf("metered reply: %s, %v", got.JSON(), err)
		}
		stock, err := EncodeResponse(reply)
		var a, b map[string]json.RawMessage
		if err != nil || json.Unmarshal(got.JSON(), &a) != nil || json.Unmarshal(stock.JSON(), &b) != nil {
			t.Fatal("invalid JSON")
		}
		if string(a["preflightMetrics"]) != `{"cpuInstructions":"72533","memoryBytes":"180011"}` {
			t.Fatalf("unexpected counters: %s", a["preflightMetrics"])
		}
		delete(a, "preflightMetrics")
		if !reflect.DeepEqual(a, b) {
			t.Fatal("standard RPC fields changed")
		}
	}
}
