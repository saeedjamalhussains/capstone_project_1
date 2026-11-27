// Package core connects to the Rust security core over its private Unix socket.
package core

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"

	pb "tsbtchain/gateway/internal/gen/tsbtv1"
)

// Dial returns a client for the core listening on socket. The socket is private to this user
// (mode 0600), so the channel needs no TLS.
func Dial(socket string) (pb.CoreClient, *grpc.ClientConn, error) {
	abs, err := filepath.Abs(socket)
	if err != nil {
		return nil, nil, err
	}
	conn, err := grpc.NewClient("unix://"+abs, grpc.WithTransportCredentials(insecure.NewCredentials()))
	if err != nil {
		return nil, nil, err
	}
	return pb.NewCoreClient(conn), conn, nil
}

// WaitForSocket waits until the core has created its socket, or the context ends.
func WaitForSocket(ctx context.Context, socket string) error {
	for {
		if fi, err := os.Stat(socket); err == nil && fi.Mode()&os.ModeSocket != 0 {
			return nil
		}
		select {
		case <-ctx.Done():
			return fmt.Errorf("the core did not open %s: %w", socket, ctx.Err())
		case <-time.After(100 * time.Millisecond):
		}
	}
}
