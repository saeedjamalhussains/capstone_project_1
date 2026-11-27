package api

// End-to-end benchmarks against the real Rust core. Build the core first (cargo build --release),
// then run: cd gateway && go test -run '^$' -bench . -benchtime 2000x ./internal/api
//
// Each "vote" op is one voter: verify (issue a code) + vote (atomic burn + encrypt + queue).
// "grpc" calls the core directly; "http" goes through the gateway handlers as the browser does.

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"tsbtchain/gateway/internal/core"
	pb "tsbtchain/gateway/internal/gen/tsbtv1"
)

const benchVoters = 200_000

type benchEnv struct {
	client pb.CoreClient
	h      http.Handler
	stop   func()
}

func startCore(b *testing.B) benchEnv {
	b.Helper()
	bin, _ := filepath.Abs("../../../target/release/tsbt-core")
	if _, err := os.Stat(bin); err != nil {
		b.Skip("core binary not built; run cargo build --release")
	}
	dir, err := os.MkdirTemp("/tmp", "tsbt-bench-")
	if err != nil {
		b.Fatal(err)
	}
	socket := filepath.Join(dir, "c.sock")
	cmd := exec.Command(bin)
	cmd.Env = append(os.Environ(), "TSBT_DATA_DIR="+dir, "TSBT_CORE_SOCKET="+socket, "TSBT_SEAL_INTERVAL_SECS=3600")
	if err := cmd.Start(); err != nil {
		b.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	if err := core.WaitForSocket(ctx, socket); err != nil {
		b.Fatal(err)
	}
	client, conn, err := core.Dial(socket)
	if err != nil {
		b.Fatal(err)
	}
	h := handlerFor(b, client)
	return benchEnv{client, h, func() {
		conn.Close()
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		os.RemoveAll(dir)
	}}
}

// handlerFor builds the gateway handler without the *testing.T helper used by unit tests.
func handlerFor(b *testing.B, client pb.CoreClient) http.Handler {
	b.Helper()
	dir := b.TempDir()
	for _, f := range []string{"index.html", "admin.html"} {
		if err := os.WriteFile(filepath.Join(dir, f), []byte("<!doctype html>"), 0o644); err != nil {
			b.Fatal(err)
		}
	}
	mux := http.NewServeMux()
	(&Server{Core: client}).Register(mux)
	return mux
}

// openElection creates and starts an election with benchVoters voters AB000000…
func openElection(b *testing.B, c pb.CoreClient) string {
	b.Helper()
	var csv strings.Builder
	csv.WriteString("voter_id,voter_name\n")
	for i := 0; i < benchVoters; i++ {
		fmt.Fprintf(&csv, "AB%06d,Voter %d\n", i, i)
	}
	ctx := context.Background()
	e, err := c.CreateElection(ctx, &pb.CreateElectionRequest{Title: "Bench", Candidates: []string{"A", "B", "C"}, VoterCsv: csv.String()})
	if err != nil {
		b.Fatal(err)
	}
	if _, err := c.Start(ctx, &pb.ElectionRef{Id: e.Id}); err != nil {
		b.Fatal(err)
	}
	return e.Id
}

func voteGRPC(b *testing.B, c pb.CoreClient, id string, n int) {
	ctx := context.Background()
	v, err := c.Verify(ctx, &pb.VerifyRequest{ElectionId: id, VoterId: fmt.Sprintf("AB%06d", n), VoterName: fmt.Sprintf("Voter %d", n)})
	if err != nil || !v.Verified {
		b.Fatalf("verify %d: %v %v", n, v, err)
	}
	if _, err := c.Vote(ctx, &pb.VoteRequest{ElectionId: id, Token: v.Token, Choice: uint64(n % 3)}); err != nil {
		b.Fatalf("vote %d: %v", n, err)
	}
}

func post(h http.Handler, path, body string) (int, map[string]any) {
	req := httptest.NewRequest("POST", path, strings.NewReader(body))
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	var out map[string]any
	_ = json.Unmarshal(rec.Body.Bytes(), &out)
	return rec.Code, out
}

func voteHTTP(b *testing.B, h http.Handler, id string, n int) {
	code, v := post(h, "/api/elections/"+id+"/verify", fmt.Sprintf(`{"voter_id":"AB%06d","voter_name":"Voter %d"}`, n, n))
	if code != 200 || v["verified"] != "yes" {
		b.Fatalf("verify %d: %d %v", n, code, v)
	}
	code, out := post(h, "/api/elections/"+id+"/vote", fmt.Sprintf(`{"token":"%s","choice":%d}`, v["token"], n%3))
	if code != 200 {
		b.Fatalf("vote %d: %d %v", n, code, out)
	}
}

func BenchmarkVoteGRPC(b *testing.B) {
	env := startCore(b)
	defer env.stop()
	id := openElection(b, env.client)
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		voteGRPC(b, env.client, id, i)
	}
}

func BenchmarkVoteHTTP(b *testing.B) {
	env := startCore(b)
	defer env.stop()
	id := openElection(b, env.client)
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		voteHTTP(b, env.h, id, i)
	}
}

// Eight booths voting at once (the core allows 20 live codes per election).
func BenchmarkVoteHTTPParallel8(b *testing.B) {
	env := startCore(b)
	defer env.stop()
	id := openElection(b, env.client)
	var next atomic.Int64
	b.SetParallelism(1)
	b.ResetTimer()
	done := make(chan struct{})
	work := make(chan int)
	for w := 0; w < 8; w++ {
		go func() {
			for n := range work {
				voteHTTP(b, env.h, id, n)
				done <- struct{}{}
			}
		}()
	}
	go func() {
		for i := 0; i < b.N; i++ {
			work <- int(next.Add(1) - 1)
		}
		close(work)
	}()
	for i := 0; i < b.N; i++ {
		<-done
	}
}

func BenchmarkListElectionsHTTP(b *testing.B) {
	env := startCore(b)
	defer env.stop()
	openElection(b, env.client)
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		req := httptest.NewRequest("GET", "/api/elections", nil)
		rec := httptest.NewRecorder()
		env.h.ServeHTTP(rec, req)
		if rec.Code != 200 {
			b.Fatal(rec.Code)
		}
	}
}

// Sealing waiting ballots through PBFT, called over gRPC (one full block = 897 ballots).
func BenchmarkSealFullBlockGRPC(b *testing.B) {
	env := startCore(b)
	defer env.stop()
	id := openElection(b, env.client)
	ctx := context.Background()
	n := 0
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		b.StopTimer()
		for k := 0; k < 896; k++ { // the 897th vote would seal automatically
			voteGRPC(b, env.client, id, n)
			n++
		}
		b.StartTimer()
		res, err := env.client.Seal(ctx, &pb.ElectionRef{Id: id})
		if err != nil || res.CommittedHeight == nil {
			b.Fatalf("seal: %v %v", res, err)
		}
	}
}
