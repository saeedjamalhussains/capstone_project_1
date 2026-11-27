// Command tsbt-gateway is the station's web front: it serves the React panels and the JSON API,
// checks the admin login, and calls the Rust security core over a private Unix socket. When
// TSBT_CORE_BIN is set it also starts the core and stops when the core stops.
package main

import (
	"context"
	"errors"
	"fmt"
	"log"
	"net/http"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"syscall"
	"time"

	"tsbtchain/gateway/internal/api"
	"tsbtchain/gateway/internal/core"
	"tsbtchain/gateway/internal/web"
)

func env(name, def string) string {
	if v := os.Getenv(name); v != "" {
		return v
	}
	return def
}

func main() {
	if err := run(); err != nil {
		log.Fatalf("error: %v", err)
	}
}

func run() error {
	bind := env("TSBT_BIND", "127.0.0.1:8080")
	webDir := env("TSBT_WEB_DIR", "frontend/dist")
	socket := env("TSBT_CORE_SOCKET", filepath.Join(env("TSBT_DATA_DIR", "data"), "core.sock"))
	coreBin := os.Getenv("TSBT_CORE_BIN")

	if err := web.Check(webDir); err != nil {
		return fmt.Errorf("the web panels are not built (%v). Run `make build`, or set TSBT_WEB_DIR", err)
	}

	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()

	coreDone := make(chan error, 1)
	if coreBin != "" {
		_ = os.Remove(socket) // a stale socket must not look like a ready core
		cmd := exec.Command(coreBin)
		cmd.Env = append(os.Environ(), "TSBT_CORE_SOCKET="+socket)
		cmd.Stdout, cmd.Stderr = os.Stdout, os.Stderr
		if err := cmd.Start(); err != nil {
			return fmt.Errorf("cannot start the core %s: %w", coreBin, err)
		}
		go func() { coreDone <- cmd.Wait() }()
		defer func() { _ = cmd.Process.Signal(os.Interrupt) }()
	}

	wait, cancel := context.WithTimeout(ctx, 60*time.Second)
	defer cancel()
	if err := core.WaitForSocket(wait, socket); err != nil {
		return err
	}
	client, conn, err := core.Dial(socket)
	if err != nil {
		return err
	}
	defer conn.Close()

	mux := http.NewServeMux()
	(&api.Server{Core: client}).Register(mux)
	web.Register(mux, webDir)
	srv := &http.Server{Addr: bind, Handler: web.Headers(mux), ReadHeaderTimeout: 10 * time.Second}

	httpDone := make(chan error, 1)
	go func() { httpDone <- srv.ListenAndServe() }()
	log.Printf("Voter panel: http://%s/   Admin panel: http://%s/admin", bind, bind)

	select {
	case <-ctx.Done():
	case err := <-coreDone:
		return fmt.Errorf("the core stopped: %v", err)
	case err := <-httpDone:
		if !errors.Is(err, http.ErrServerClosed) {
			return err
		}
	}
	shutdown, done := context.WithTimeout(context.Background(), 5*time.Second)
	defer done()
	return srv.Shutdown(shutdown)
}
