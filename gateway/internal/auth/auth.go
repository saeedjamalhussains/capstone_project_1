// Package auth checks the admin login sent with each admin request.
package auth

import (
	"crypto/subtle"
	"net/http"
)

// The one admin account of the station (development build). Replace with officer accounts
// before any real election.
const (
	Username = "admin"
	Password = "admin1234"
)

// Admin reports whether the request carries the right x-admin-user and x-admin-password.
// Both values are always compared in constant time, so timing does not show which was wrong.
func Admin(r *http.Request) bool {
	user := subtle.ConstantTimeCompare([]byte(r.Header.Get("x-admin-user")), []byte(Username))
	pass := subtle.ConstantTimeCompare([]byte(r.Header.Get("x-admin-password")), []byte(Password))
	return user&pass == 1
}
