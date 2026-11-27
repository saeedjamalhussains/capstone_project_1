// Package api is the station's HTTP + JSON API. It checks requests and the admin login, then
// calls the Rust security core over gRPC. Paths and JSON shapes match frontend/src/shared/api.ts.
package api

import (
	"context"
	"encoding/csv"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"regexp"
	"strings"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"

	"tsbtchain/gateway/internal/auth"
	pb "tsbtchain/gateway/internal/gen/tsbtv1"
)

// MaxBody is the largest request body accepted (a voter list can be a few MB).
const MaxBody = 5 << 20

// Timeout bounds each call to the core.
const Timeout = 10 * time.Second

// Server holds the core client.
type Server struct {
	Core pb.CoreClient
}

// Register adds every API route to mux.
func (s *Server) Register(mux *http.ServeMux) {
	mux.HandleFunc("GET /api/elections", s.listElections)
	mux.HandleFunc("POST /api/elections/{id}/verify", s.verify)
	mux.HandleFunc("POST /api/elections/{id}/vote", s.vote)
	mux.HandleFunc("GET /api/elections/{id}/chain", s.chain)
	mux.HandleFunc("GET /api/elections/{id}/audit", s.audit)
	mux.HandleFunc("GET /api/elections/{id}/results", s.results)
	mux.HandleFunc("GET /api/receipt/{ballot}", s.receipt)

	mux.HandleFunc("GET /api/admin/check", admin(s.adminCheck))
	mux.HandleFunc("POST /api/admin/elections", admin(s.createElection))
	mux.HandleFunc("POST /api/admin/elections/{id}/voters", admin(s.setVoters))
	mux.HandleFunc("POST /api/admin/elections/{id}/schedule", admin(s.setSchedule))
	mux.HandleFunc("POST /api/admin/elections/{id}/delete", admin(s.deleteElection))
	mux.HandleFunc("POST /api/admin/elections/{id}/seal", admin(s.seal))
	mux.HandleFunc("GET /api/admin/elections/{id}/validators", admin(s.validators))
	mux.HandleFunc("POST /api/admin/elections/{id}/validators/{node}", admin(s.setValidator))
	mux.HandleFunc("GET /api/admin/elections/{id}/export/{kind}", admin(s.export))
	mux.HandleFunc("POST /api/admin/elections/{id}/{action}", admin(s.lifecycle))
}

// ---------- helpers ----------

type grpcOption = grpc.CallOption

type apiError struct {
	code int
	msg  string
}

func (e apiError) Error() string { return e.msg }

func badRequest(msg string) error { return apiError{http.StatusBadRequest, msg} }

func writeJSON(w http.ResponseWriter, code int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(code)
	_ = json.NewEncoder(w).Encode(v)
}

// fail answers every error as JSON {"error": message} with a matching HTTP status.
func fail(w http.ResponseWriter, err error) {
	var ae apiError
	if errors.As(err, &ae) {
		writeJSON(w, ae.code, map[string]string{"error": ae.msg})
		return
	}
	st, _ := status.FromError(err)
	code := map[codes.Code]int{
		codes.InvalidArgument:    http.StatusBadRequest,
		codes.NotFound:           http.StatusNotFound,
		codes.FailedPrecondition: http.StatusConflict,
		codes.PermissionDenied:   http.StatusForbidden,
		codes.ResourceExhausted:  http.StatusTooManyRequests,
		codes.Unavailable:        http.StatusServiceUnavailable,
		codes.Unauthenticated:    http.StatusUnauthorized,
		codes.DeadlineExceeded:   http.StatusGatewayTimeout,
	}[st.Code()]
	msg := st.Message()
	if code == 0 {
		code, msg = http.StatusInternalServerError, "the server hit an unexpected error"
	}
	writeJSON(w, code, map[string]string{"error": msg})
}

func admin(next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if !auth.Admin(r) {
			fail(w, apiError{http.StatusUnauthorized, "wrong admin username or password"})
			return
		}
		next(w, r)
	}
}

// decode reads a JSON body into v. Required fields are pointers; nil means missing.
func decode(w http.ResponseWriter, r *http.Request, v any) error {
	r.Body = http.MaxBytesReader(w, r.Body, MaxBody)
	if err := json.NewDecoder(r.Body).Decode(v); err != nil && !errors.Is(err, io.EOF) {
		return badRequest("the request is not valid: " + err.Error())
	}
	return nil
}

func required[T any](field string, p *T) (T, error) {
	if p == nil {
		var zero T
		return zero, badRequest(fmt.Sprintf("the request is not valid: missing field `%s`", field))
	}
	return *p, nil
}

func ctx(r *http.Request) (context.Context, context.CancelFunc) {
	return context.WithTimeout(r.Context(), Timeout)
}

// ---------- JSON views (same shapes as before) ----------

type electionJSON struct {
	ID         string   `json:"id"`
	Title      string   `json:"title"`
	Candidates []string `json:"candidates"`
	Status     string   `json:"status"`
	Declared   bool     `json:"declared"`
	Label      string   `json:"label"`
	CreatedAt  uint64   `json:"created_at"`
	StartsAt   *uint64  `json:"starts_at"`
	EndsAt     *uint64  `json:"ends_at"`
	Voters     uint64   `json:"voters"`
	Votes      uint64   `json:"votes"`
}

func election(e *pb.Election) electionJSON {
	c := e.GetCandidates()
	if c == nil {
		c = []string{}
	}
	return electionJSON{e.GetId(), e.GetTitle(), c, e.GetStatus(), e.GetDeclared(), e.GetLabel(),
		e.GetCreatedAt(), e.StartsAt, e.EndsAt, e.GetVoters(), e.GetVotes()}
}

type nodeJSON struct {
	ID     uint32 `json:"id"`
	State  string `json:"state"`
	Height uint64 `json:"height"`
}

func validatorsJSON(v *pb.ValidatorsView) map[string]any {
	nodes := make([]nodeJSON, 0, len(v.GetNodes()))
	for _, n := range v.GetNodes() {
		nodes = append(nodes, nodeJSON{n.GetId(), n.GetState(), n.GetHeight()})
	}
	last := v.GetLastRound()
	if last == nil {
		last = []string{}
	}
	return map[string]any{
		"nodes": nodes, "quorum": v.GetQuorum(), "faults_tolerated": v.GetFaultsTolerated(),
		"last_round": last, "last_round_micros": v.LastRoundMicros, "active_tokens": v.GetActiveTokens(),
		"startup_millis": v.GetStartupMillis(),
	}
}

// ---------- public routes ----------

func (s *Server) listElections(w http.ResponseWriter, r *http.Request) {
	c, cancel := ctx(r)
	defer cancel()
	list, err := s.Core.ListElections(c, &pb.Empty{})
	if err != nil {
		fail(w, err)
		return
	}
	out := make([]electionJSON, 0, len(list.GetElections()))
	for _, e := range list.GetElections() {
		out = append(out, election(e))
	}
	writeJSON(w, http.StatusOK, map[string]any{"elections": out})
}

func (s *Server) verify(w http.ResponseWriter, r *http.Request) {
	var body struct {
		VoterID   *string `json:"voter_id"`
		VoterName *string `json:"voter_name"`
	}
	if err := decode(w, r, &body); err != nil {
		fail(w, err)
		return
	}
	id, err := required("voter_id", body.VoterID)
	if err != nil {
		fail(w, err)
		return
	}
	name, err := required("voter_name", body.VoterName)
	if err != nil {
		fail(w, err)
		return
	}
	c, cancel := ctx(r)
	defer cancel()
	res, err := s.Core.Verify(c, &pb.VerifyRequest{ElectionId: r.PathValue("id"), VoterId: id, VoterName: name})
	if err != nil {
		fail(w, err)
		return
	}
	if !res.GetVerified() {
		writeJSON(w, http.StatusOK, map[string]any{"verified": "no"})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"verified": "yes", "token": res.GetToken(), "expires_in": res.GetExpiresIn()})
}

func (s *Server) vote(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Token  *string `json:"token"`
		Choice *uint64 `json:"choice"`
	}
	if err := decode(w, r, &body); err != nil {
		fail(w, err)
		return
	}
	token, err := required("token", body.Token)
	if err != nil {
		fail(w, err)
		return
	}
	choice, err := required("choice", body.Choice)
	if err != nil {
		fail(w, err)
		return
	}
	c, cancel := ctx(r)
	defer cancel()
	res, err := s.Core.Vote(c, &pb.VoteRequest{ElectionId: r.PathValue("id"), Token: token, Choice: choice})
	if err != nil {
		fail(w, err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"receipt": res.GetReceipt(), "status": res.GetStatus()})
}

func (s *Server) chain(w http.ResponseWriter, r *http.Request) {
	c, cancel := ctx(r)
	defer cancel()
	v, err := s.Core.Chain(c, &pb.ElectionRef{Id: r.PathValue("id")})
	if err != nil {
		fail(w, err)
		return
	}
	blocks := make([]map[string]any, 0, len(v.GetBlocks()))
	for _, b := range v.GetBlocks() {
		signers := b.GetSigners()
		if signers == nil {
			signers = []uint32{}
		}
		blocks = append(blocks, map[string]any{"height": b.GetHeight(), "hash": b.GetHash(), "prev_hash": b.GetPrevHash(),
			"timestamp": b.GetTimestamp(), "ballots": b.GetBallots(), "signers": signers})
	}
	writeJSON(w, http.StatusOK, map[string]any{"election": election(v.GetElection()), "chain_id": v.GetChainId(),
		"height": v.GetHeight(), "blocks": blocks, "pending": v.GetPending()})
}

func (s *Server) audit(w http.ResponseWriter, r *http.Request) {
	c, cancel := ctx(r)
	defer cancel()
	a, err := s.Core.Audit(c, &pb.ElectionRef{Id: r.PathValue("id")})
	if err != nil {
		fail(w, err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"chain_valid": a.GetChainValid(), "ballots_well_formed": a.GetBallotsWellFormed(),
		"ballots_on_chain": a.GetBallotsOnChain(), "pending": a.GetPending(), "voters_marked_voted": a.GetVotersMarkedVoted(),
		"counts_consistent": a.GetCountsConsistent(), "audit_millis": a.GetAuditMillis()})
}

func (s *Server) results(w http.ResponseWriter, r *http.Request) {
	c, cancel := ctx(r)
	defer cancel()
	res, err := s.Core.Results(c, &pb.ElectionRef{Id: r.PathValue("id")})
	if err != nil {
		fail(w, err)
		return
	}
	out := map[string]any{"title": res.GetTitle(), "outcome": res.GetOutcome()}
	switch res.GetOutcome() {
	case "winner":
		out["winner"], out["margin"] = res.GetWinner(), res.GetMargin()
	case "tie":
		out["tied"] = res.GetTied()
	}
	writeJSON(w, http.StatusOK, out)
}

func (s *Server) receipt(w http.ResponseWriter, r *http.Request) {
	c, cancel := ctx(r)
	defer cancel()
	res, err := s.Core.Receipt(c, &pb.ReceiptRequest{Ballot: r.PathValue("ballot")})
	if err != nil {
		fail(w, err)
		return
	}
	out := map[string]any{"status": res.GetStatus()}
	if res.GetStatus() != "not_found" {
		out["election_id"], out["election"] = res.GetElectionId(), res.GetElection()
	}
	if res.Height != nil {
		out["height"] = res.GetHeight()
	}
	writeJSON(w, http.StatusOK, out)
}

// ---------- admin routes ----------

func (s *Server) adminCheck(w http.ResponseWriter, r *http.Request) {
	c, cancel := ctx(r)
	defer cancel()
	st, err := s.Core.AdminStatus(c, &pb.Empty{})
	if err != nil {
		fail(w, err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"admin": true, "lockout_secs": st.LockoutSecs, "recent_wrong_codes": st.GetRecentWrongCodes()})
}

func (s *Server) createElection(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Title      *string  `json:"title"`
		Candidates []string `json:"candidates"`
		VoterCSV   *string  `json:"voter_csv"`
		StartsAt   *uint64  `json:"starts_at"`
		EndsAt     *uint64  `json:"ends_at"`
	}
	if err := decode(w, r, &body); err != nil {
		fail(w, err)
		return
	}
	title, err := required("title", body.Title)
	if err != nil {
		fail(w, err)
		return
	}
	csv, err := required("voter_csv", body.VoterCSV)
	if err != nil {
		fail(w, err)
		return
	}
	c, cancel := ctx(r)
	defer cancel()
	e, err := s.Core.CreateElection(c, &pb.CreateElectionRequest{Title: title, Candidates: body.Candidates, VoterCsv: csv,
		StartsAt: body.StartsAt, EndsAt: body.EndsAt})
	if err != nil {
		fail(w, err)
		return
	}
	writeJSON(w, http.StatusOK, election(e))
}

func (s *Server) setVoters(w http.ResponseWriter, r *http.Request) {
	var body struct {
		VoterCSV *string `json:"voter_csv"`
	}
	if err := decode(w, r, &body); err != nil {
		fail(w, err)
		return
	}
	csv, err := required("voter_csv", body.VoterCSV)
	if err != nil {
		fail(w, err)
		return
	}
	c, cancel := ctx(r)
	defer cancel()
	e, err := s.Core.SetVoters(c, &pb.SetVotersRequest{ElectionId: r.PathValue("id"), VoterCsv: csv})
	if err != nil {
		fail(w, err)
		return
	}
	writeJSON(w, http.StatusOK, election(e))
}

func (s *Server) setSchedule(w http.ResponseWriter, r *http.Request) {
	var body struct {
		StartsAt *uint64 `json:"starts_at"`
		EndsAt   *uint64 `json:"ends_at"`
	}
	if err := decode(w, r, &body); err != nil {
		fail(w, err)
		return
	}
	c, cancel := ctx(r)
	defer cancel()
	e, err := s.Core.SetSchedule(c, &pb.SetScheduleRequest{ElectionId: r.PathValue("id"), StartsAt: body.StartsAt, EndsAt: body.EndsAt})
	if err != nil {
		fail(w, err)
		return
	}
	writeJSON(w, http.StatusOK, election(e))
}

// lifecycle handles start, end and declare.
func (s *Server) lifecycle(w http.ResponseWriter, r *http.Request) {
	calls := map[string]func(context.Context, *pb.ElectionRef, ...grpcOption) (*pb.Election, error){
		"start":   s.Core.Start,
		"end":     s.Core.End,
		"declare": s.Core.Declare,
	}
	call, ok := calls[r.PathValue("action")]
	if !ok {
		fail(w, apiError{http.StatusNotFound, "there is no such action"})
		return
	}
	c, cancel := ctx(r)
	defer cancel()
	e, err := call(c, &pb.ElectionRef{Id: r.PathValue("id")})
	if err != nil {
		fail(w, err)
		return
	}
	writeJSON(w, http.StatusOK, election(e))
}

func (s *Server) deleteElection(w http.ResponseWriter, r *http.Request) {
	c, cancel := ctx(r)
	defer cancel()
	id := r.PathValue("id")
	if _, err := s.Core.Delete(c, &pb.ElectionRef{Id: id}); err != nil {
		fail(w, err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"deleted": id})
}

func (s *Server) seal(w http.ResponseWriter, r *http.Request) {
	c, cancel := ctx(r)
	defer cancel()
	res, err := s.Core.Seal(c, &pb.ElectionRef{Id: r.PathValue("id")})
	if err != nil {
		fail(w, err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"committed_height": res.CommittedHeight})
}

func (s *Server) validators(w http.ResponseWriter, r *http.Request) {
	c, cancel := ctx(r)
	defer cancel()
	v, err := s.Core.Validators(c, &pb.ElectionRef{Id: r.PathValue("id")})
	if err != nil {
		fail(w, err)
		return
	}
	writeJSON(w, http.StatusOK, validatorsJSON(v))
}

func (s *Server) setValidator(w http.ResponseWriter, r *http.Request) {
	var node uint32
	if _, err := fmt.Sscan(r.PathValue("node"), &node); err != nil {
		fail(w, badRequest("the computer number is not valid"))
		return
	}
	var body struct {
		State *string `json:"state"`
	}
	if err := decode(w, r, &body); err != nil {
		fail(w, err)
		return
	}
	state, err := required("state", body.State)
	if err != nil {
		fail(w, err)
		return
	}
	c, cancel := ctx(r)
	defer cancel()
	v, err := s.Core.SetValidator(c, &pb.SetValidatorRequest{ElectionId: r.PathValue("id"), Node: node, State: state})
	if err != nil {
		fail(w, err)
		return
	}
	writeJSON(w, http.StatusOK, validatorsJSON(v))
}

var unsafeName = regexp.MustCompile(`[^A-Za-z0-9]+`)

// export sends one election as a CSV download: "summary" (the election and its declared
// result) or "voters" (each voter's ID, name and whether they voted).
func (s *Server) export(w http.ResponseWriter, r *http.Request) {
	c, cancel := ctx(r)
	defer cancel()
	id, kind := r.PathValue("id"), r.PathValue("kind")
	if kind != "summary" && kind != "voters" {
		fail(w, apiError{http.StatusNotFound, "there is no such export"})
		return
	}
	list, err := s.Core.ListElections(c, &pb.Empty{})
	if err != nil {
		fail(w, err)
		return
	}
	var e *pb.Election
	for _, x := range list.GetElections() {
		if x.GetId() == id {
			e = x
		}
	}
	if e == nil {
		fail(w, apiError{http.StatusNotFound, "there is no such election"})
		return
	}
	var rows [][]string
	if kind == "voters" {
		res, err := s.Core.ExportVoters(c, &pb.ElectionRef{Id: id})
		if err != nil {
			fail(w, err)
			return
		}
		rows = append(rows, []string{"voter_id", "voter_name", "voted"})
		for _, v := range res.GetVoters() {
			voted := "no"
			if v.GetVoted() {
				voted = "yes"
			}
			rows = append(rows, []string{v.GetVoterId(), v.GetVoterName(), voted})
		}
	} else {
		result, winner, margin := "not declared", "", ""
		if e.GetDeclared() {
			res, err := s.Core.Results(c, &pb.ElectionRef{Id: id})
			if err != nil {
				fail(w, err)
				return
			}
			switch res.GetOutcome() {
			case "winner":
				result, winner, margin = "winner", res.GetWinner(), fmt.Sprint(res.GetMargin())
			case "tie":
				result, winner = "tie", strings.Join(res.GetTied(), "; ")
			default:
				result = "no votes"
			}
		}
		rows = [][]string{
			{"election_id", "title", "status", "candidates", "voters", "votes_cast", "result", "winner", "margin"},
			{id, e.GetTitle(), e.GetStatus(), strings.Join(e.GetCandidates(), "; "),
				fmt.Sprint(e.GetVoters()), fmt.Sprint(e.GetVotes()), result, winner, margin},
		}
	}
	name := strings.Trim(unsafeName.ReplaceAllString(e.GetTitle(), "_"), "_") + "_" + kind + ".csv"
	w.Header().Set("Content-Type", "text/csv; charset=utf-8")
	w.Header().Set("Content-Disposition", `attachment; filename="`+name+`"`)
	cw := csv.NewWriter(w)
	_ = cw.WriteAll(rows)
}
