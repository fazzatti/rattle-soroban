package preflight

import (
	"encoding/json"
	"os"

	protocol "github.com/stellar/go-stellar-sdk/protocols/rpc"
)

// This file is copied only into the standalone comparison build of stellar-rpc.
// Serialize the meters that GetPreflight already populated. No second execution,
// changes to the host budget, or invented Core diagnostic events.
type simulationMeters struct {
	CPUInstructions uint64 `json:"cpuInstructions,string"`
	MemoryBytes     uint64 `json:"memoryBytes,string"`
}

func encodeWithMeters(cfg workerConfig, p Preflight, reply protocol.SimulateTransactionResponse) (Response, error) {
	if !cfg.EnableDebug || cfg.NetworkPassphrase != "Standalone Network ; February 2017" ||
		os.Getenv("RATTLE_RPC_PREFLIGHT_METRICS") != "1" || reply.Error != "" || len(p.Result) == 0 {
		return EncodeResponse(reply)
	}
	// Only a successful host-function invocation has a return ScVal.
	// TTL and restore preflights do not carry a measured memory value.
	body, err := json.Marshal(struct {
		protocol.SimulateTransactionResponse
		Meters simulationMeters `json:"preflightMetrics"`
	}{reply, simulationMeters{CPUInstructions: p.CPUInstructions, MemoryBytes: p.MemoryBytes}})
	if err != nil {
		return Response{}, err
	}
	return Response{body: body}, nil
}
