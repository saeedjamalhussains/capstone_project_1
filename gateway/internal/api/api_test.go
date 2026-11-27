package api

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"

	pb "tsbtchain/gateway/internal/gen/tsbtv1"
	"tsbtchain/gateway/internal/web"
)

// fakeCore answers only the calls a test sets; any other call panics (nil embedded interface).
type fakeCore struct {
	pb.CoreClient
	calls   int
	list    func() (*pb.ElectionList, error)
	verify  func(*pb.VerifyRequest) (*pb.VerifyResponse, error)
	chain   func(*pb.ElectionRef) (*pb.ChainView, error)
	start   func(*pb.ElectionRef) (*pb.Election, error)
	vote    func(*pb.VoteRequest) (*pb.VoteResponse, error)
	receipt func(*pb.ReceiptRequest) (*pb.ReceiptResponse, error)
}

func (f *fakeCore) ListElections(context.Context, *pb.Empty, ...grpc.CallOption) (*pb.ElectionList, error) {
	f.calls++
	return f.list()
}
func (f *fakeCore) Verify(_ context.Context, r *pb.VerifyRequest, _ ...grpc.CallOption) (*pb.VerifyResponse, error) {
	f.calls++
	return f.verify(r)
}
func (f *fakeCore) Chain(_ context.Context, r *pb.ElectionRef, _ ...grpc.CallOption) (*pb.ChainView, error) {
	f.calls++
	return f.chain(r)
}
func (f *fakeCore) Start(_ context.Context, r *pb.ElectionRef, _ ...grpc.CallOption) (*pb.Election, error) {
	f.calls++
	return f.start(r)
}
func (f *fakeCore) Vote(_ context.Context, r *pb.VoteRequest, _ ...grpc.CallOption) (*pb.VoteResponse, error) {
	f.calls++
	return f.vote(r)
}
func (f *fakeCore) Receipt(_ context.Context, r *pb.ReceiptRequest, _ ...grpc.CallOption) (*pb.ReceiptResponse, error) {
	f.calls++
	return f.receipt(r)
}

func handler(t *testing.T, core pb.CoreClient) http.Handler {
	t.Helper()
	dir := t.TempDir()
	must := func(err error) {
		if err != nil {
			t.Fatal(err)
		}
	}
	must(os.MkdirAll(filepath.Join(dir, "assets"), 0o755))
	must(os.WriteFile(filepath.Join(dir, "index.html"), []byte("<!doctype html><title>voter</title>"), 0o644))
	must(os.WriteFile(filepath.Join(dir, "admin.html"), []byte("<!doctype html><title>admin</title>"), 0o644))
	must(os.WriteFile(filepath.Join(dir, "assets", "app.js"), []byte("console.log(1)"), 0o644))
	mux := http.NewServeMux()
	(&Server{Core: core}).Register(mux)
	web.Register(mux, dir)
	return web.Headers(mux)
}

func do(h http.Handler, method, path, body string, admin bool) (int, map[string]any, http.Header) {
	req := httptest.NewRequest(method, path, strings.NewReader(body))
	if admin {
		req.Header.Set("x-admin-user", "admin")
		req.Header.Set("x-admin-password", "admin1234")
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	var out map[string]any
	_ = json.Unmarshal(rec.Body.Bytes(), &out)
	return rec.Code, out, rec.Header()
}

func TestAdminRoutesNeedTheRightLogin(t *testing.T) {
	core := &fakeCore{}
	h := handler(t, core)
	for _, tc := range []struct{ user, pass string }{{"admin", "admin12345"}, {"root", "admin1234"}, {"", ""}} {
		req := httptest.NewRequest("POST", "/api/admin/elections/0123456789abcdef/start", nil)
		req.Header.Set("x-admin-user", tc.user)
		req.Header.Set("x-admin-password", tc.pass)
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, req)
		if rec.Code != http.StatusUnauthorized || !strings.Contains(rec.Body.String(), "wrong admin username or password") {
			t.Fatalf("%s/%s: got %d %s", tc.user, tc.pass, rec.Code, rec.Body)
		}
	}
	if core.calls != 0 {
		t.Fatalf("core was called %d times without a valid login", core.calls)
	}
}

func TestBadRequestsGetJSONErrorsWithoutReachingTheCore(t *testing.T) {
	core := &fakeCore{}
	h := handler(t, core)
	for _, body := range []string{`{bad`, `{"token":"1234567","choice":-1}`, `{"choice":0}`} {
		code, out, _ := do(h, "POST", "/api/elections/0123456789abcdef/vote", body, false)
		if code != http.StatusBadRequest || !strings.Contains(out["error"].(string), "not valid") {
			t.Fatalf("%s: got %d %v", body, code, out)
		}
	}
	if core.calls != 0 {
		t.Fatal("a malformed request reached the core (and could count towards the lockout)")
	}
	code, out, _ := do(h, "POST", "/api/admin/elections/0123456789abcdef/explode", "{}", true)
	if code != http.StatusNotFound || out["error"] != "there is no such action" {
		t.Fatalf("unknown action: %d %v", code, out)
	}
}

func TestCoreErrorsMapToHTTPStatus(t *testing.T) {
	for _, tc := range []struct {
		code codes.Code
		want int
		msg  string
	}{
		{codes.InvalidArgument, 400, "bad"},
		{codes.NotFound, 404, "there is no such election"},
		{codes.FailedPrecondition, 409, "voting has not started yet"},
		{codes.PermissionDenied, 403, "the result has not been declared yet"},
		{codes.ResourceExhausted, 429, "locked"},
		{codes.Unavailable, 503, "busy"},
		{codes.Internal, 500, "the server hit an unexpected error"},
	} {
		core := &fakeCore{chain: func(*pb.ElectionRef) (*pb.ChainView, error) { return nil, status.Error(tc.code, tc.msg) }}
		code, out, _ := do(handler(t, core), "GET", "/api/elections/0123456789abcdef/chain", "", false)
		if code != tc.want || out["error"] != tc.msg {
			t.Fatalf("%v: got %d %v", tc.code, code, out)
		}
	}
}

func TestJSONShapesMatchTheFrontend(t *testing.T) {
	core := &fakeCore{
		list: func() (*pb.ElectionList, error) {
			return &pb.ElectionList{Elections: []*pb.Election{{Id: "e1", Title: "T", Status: "draft", Label: "draft"}}}, nil
		},
		verify: func(r *pb.VerifyRequest) (*pb.VerifyResponse, error) {
			if r.VoterName == "Asha Rao" {
				return &pb.VerifyResponse{Verified: true, Token: "1234567", ExpiresIn: 120}, nil
			}
			return &pb.VerifyResponse{}, nil
		},
		receipt: func(*pb.ReceiptRequest) (*pb.ReceiptResponse, error) { return &pb.ReceiptResponse{Status: "not_found"}, nil },
	}
	h := handler(t, core)
	_, out, _ := do(h, "GET", "/api/elections", "", false)
	e := out["elections"].([]any)[0].(map[string]any)
	if v, ok := e["starts_at"]; !ok || v != nil {
		t.Fatalf("starts_at must be present and null: %v", e)
	}
	if c, ok := e["candidates"].([]any); !ok || len(c) != 0 {
		t.Fatalf("candidates must be an empty array: %v", e)
	}
	_, out, _ = do(h, "POST", "/api/elections/e1/verify", `{"voter_id":"AB1","voter_name":"Nobody"}`, false)
	if len(out) != 1 || out["verified"] != "no" {
		t.Fatalf("verify no: %v", out)
	}
	_, out, _ = do(h, "POST", "/api/elections/e1/verify", `{"voter_id":"AB1","voter_name":"Asha Rao"}`, false)
	if out["verified"] != "yes" || out["token"] != "1234567" || out["expires_in"] != 120.0 {
		t.Fatalf("verify yes: %v", out)
	}
	_, out, _ = do(h, "GET", "/api/receipt/abc", "", false)
	if len(out) != 1 || out["status"] != "not_found" {
		t.Fatalf("receipt: %v", out)
	}
}

func TestPagesAndAPIHaveSecurityHeaders(t *testing.T) {
	core := &fakeCore{list: func() (*pb.ElectionList, error) { return &pb.ElectionList{}, nil }}
	h := handler(t, core)
	for _, tc := range []struct {
		path string
		want int
	}{
		{"/", 200}, {"/admin", 200}, {"/assets/app.js", 200}, {"/assets/missing.js", 404},
		{"/assets/", 404}, {"/api/elections", 200},
		// Path traversal is cleaned and redirected, never served (307 to /index.html, which is 404).
		{"/assets/../index.html", http.StatusTemporaryRedirect}, {"/index.html", 404},
	} {
		code, _, hdr := do(h, "GET", tc.path, "", false)
		if code != tc.want {
			t.Fatalf("%s: got %d, want %d", tc.path, code, tc.want)
		}
		csp := hdr.Get("Content-Security-Policy")
		if !strings.Contains(csp, "default-src 'self'") || !strings.Contains(csp, "script-src 'self'") || hdr.Get("X-Frame-Options") != "DENY" {
			t.Fatalf("%s: missing security headers: %v", tc.path, hdr)
		}
	}
}
