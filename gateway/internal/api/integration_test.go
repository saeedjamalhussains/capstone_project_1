package api

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"tsbtchain/gateway/internal/core"
)

// TestWithTheRealCore starts the built Rust core and runs a short election through the
// gateway's HTTP API. Build the core first: `cargo build --release` (make test does this).
func TestWithTheRealCore(t *testing.T) {
	bin, _ := filepath.Abs("../../../target/release/tsbt-core")
	if _, err := os.Stat(bin); err != nil {
		t.Skip("core binary not built; run cargo build --release")
	}
	dir, err := os.MkdirTemp("/tmp", "tsbt-gw-") // short path: Unix sockets are limited to ~100 bytes
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(dir)
	socket := filepath.Join(dir, "c.sock")
	cmd := exec.Command(bin)
	cmd.Env = append(os.Environ(), "TSBT_DATA_DIR="+dir, "TSBT_CORE_SOCKET="+socket)
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	defer func() { _ = cmd.Process.Kill(); _ = cmd.Wait() }()

	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	if err := core.WaitForSocket(ctx, socket); err != nil {
		t.Fatal(err)
	}
	if fi, _ := os.Stat(socket); fi.Mode().Perm() != 0o600 {
		t.Fatalf("socket mode is %v, want 0600", fi.Mode().Perm())
	}
	client, conn, err := core.Dial(socket)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	h := handler(t, client)

	call := func(method, path string, body any, admin bool) (int, map[string]any) {
		b, _ := json.Marshal(body)
		req := httptest.NewRequest(method, path, strings.NewReader(string(b)))
		if admin {
			req.Header.Set("x-admin-user", "admin")
			req.Header.Set("x-admin-password", "admin1234")
		}
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, req)
		var out map[string]any
		_ = json.Unmarshal(rec.Body.Bytes(), &out)
		return rec.Code, out
	}

	code, e := call("POST", "/api/admin/elections", map[string]any{
		"title": "Gateway test", "candidates": []string{"Alpha", "Beta"},
		"voter_csv": "voter_id,voter_name\nAB1001,Asha Rao\n",
	}, true)
	if code != http.StatusOK || e["status"] != "draft" {
		t.Fatalf("create: %d %v", code, e)
	}
	id := e["id"].(string)
	if code, out := call("POST", "/api/elections/"+id+"/verify", map[string]string{"voter_id": "AB1001", "voter_name": "Asha Rao"}, false); code != http.StatusConflict {
		t.Fatalf("verify before start: %d %v", code, out)
	}
	call("POST", "/api/admin/elections/"+id+"/start", map[string]any{}, true)
	_, v := call("POST", "/api/elections/"+id+"/verify", map[string]string{"voter_id": "AB1001", "voter_name": "Asha Rao"}, false)
	if v["verified"] != "yes" {
		t.Fatalf("verify: %v", v)
	}
	code, vote := call("POST", "/api/elections/"+id+"/vote", map[string]any{"token": v["token"], "choice": 1}, false)
	if code != http.StatusOK || len(vote["receipt"].(string)) != 64 {
		t.Fatalf("vote: %d %v", code, vote)
	}
	if code, _ := call("POST", "/api/elections/"+id+"/vote", map[string]any{"token": v["token"], "choice": 1}, false); code != http.StatusBadRequest {
		t.Fatalf("second vote with the same code: %d", code)
	}
	if _, s := call("POST", "/api/admin/elections/"+id+"/seal", map[string]any{}, true); s["committed_height"] != 1.0 {
		t.Fatalf("seal: %v", s)
	}
	if _, a := call("GET", "/api/elections/"+id+"/audit", nil, false); a["chain_valid"] != true || a["counts_consistent"] != true {
		t.Fatalf("audit: %v", a)
	}
	call("POST", "/api/admin/elections/"+id+"/end", map[string]any{}, true)
	call("POST", "/api/admin/elections/"+id+"/declare", map[string]any{}, true)
	if _, r := call("GET", "/api/elections/"+id+"/results", nil, false); r["winner"] != "Beta" || r["margin"] != 1.0 {
		t.Fatalf("results: %v", r)
	}
}
