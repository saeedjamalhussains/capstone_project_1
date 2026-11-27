# TSBTChain

TSBTChain is an electronic voting system. It keeps the votes on a private blockchain.

This is the development version. Use it only for tests and development.

For the full procedures, refer to the [User Guide](GUIDE.md).

## Basis: the ECI EVM and VVPAT

TSBTChain uses the principles of the Electronic Voting Machine (EVM) and the Voter Verifiable
Paper Audit Trail (VVPAT). The Election Commission of India (ECI) uses these machines.

| EVM and VVPAT | TSBTChain |
|---------------|-----------|
| The presiding officer pushes **Ballot** to permit one vote. | A 7-digit voting code permits one vote. The station deletes it after the vote. |
| Indelible ink stops a second vote. | The Dynamic Election Identity stops a second vote. |
| One Control Unit keeps the count. | Four PBFT nodes keep the chain. One node can fail. |
| The VVPAT slip lets the voter see the vote. | The receipt lets the voter check that the vote is stored. |
| The EVM has no network. | The final units will work offline with cable connections only. |

For the full comparison, the gaps and the roadmap, refer to [ROADMAP.md](ROADMAP.md).

## 1. What the system does

- The system gives each voter a one-time identity for each election. This identity is a
  Dynamic Election Identity (DEI). The system makes it with SHA3-512.
- The DEI does not show the name of the voter. The DEI stops a voter who tries to vote two times.
- The system gives each voter a 7-digit voting code. This code is a Time-Bound Soulbound
  Token (TSBT).
- A voter cannot give the voting code to a different person.
- The voting code stops after a fixed time. The default time is 120 seconds.
- When the voter casts the vote, the system deletes the voting code immediately.
  One database transaction does this.
- The system encrypts each vote with XChaCha20-Poly1305.
- Four validator nodes put the votes into blocks. They use Practical Byzantine Fault
  Tolerance (PBFT). The system continues to save votes if one node stops or cheats.

## 2. Parts of the system

| Folder      | Contents |
|-------------|----------|
| `core/`     | The security core, in Rust. It keeps every key and ballot: identities, voting codes, encryption, the PBFT nodes and the chain. It listens only on a private local socket. |
| `gateway/`  | The web gateway, in Go. It serves the panels and the JSON API, checks the admin login and calls the core. It starts the core itself. |
| `proto/`    | The gRPC contract between the gateway and the core. |
| `frontend/` | The web panels, in React and TypeScript. `src/voter/` is the voter booth. `src/admin/` is the admin panel. `src/shared/` is the code that the two panels use. |
| `Makefile`  | The short commands for the project. |

## 3. Necessary software

- Rust, version 1.88 or later.
- Go, version 1.22 or later, and `protoc` (only to change `proto/`).
- Node.js, version 20.19 or later.
- `make`.

## 4. Quick start

Do these steps in the root folder of the project.

1. Install the frontend packages. Do this step one time only:

   ```bash
   make setup
   ```

2. Build and start the station:

   ```bash
   make run
   ```

3. Open the voter booth: <http://127.0.0.1:8080/>
4. Open the admin panel: <http://127.0.0.1:8080/admin>
5. Log in to the admin panel:
   - Username: `admin`
   - Password: `admin1234`

> **WARNING:** The admin password is fixed in `gateway/internal/auth/auth.go`. Everyone who can read
> this file knows the password. Change the password before you use the system for a real election.

## 5. Commands

| Command      | Result |
|--------------|--------|
| `make setup` | Installs the frontend packages and the Go modules. |
| `make build` | Builds the web panels, the Rust core and the Go gateway. |
| `make run`   | Builds and starts the station on port 8080. |
| `make dev`   | Starts the web panels with live reload on port 5173. Start `make run` in a different terminal first. |
| `make test`  | Runs the Rust tests, the Go tests and the TypeScript type check. |
| `make proto` | Regenerates the Go gRPC code after a change to `proto/`. |
| `make bench` | Measures the speed of the system. |
| `make clean` | Deletes the build files. |

## 6. Settings

All settings are optional. To change a setting, set the environment variable before you start the station.

| Variable                  | Default          | Function |
|---------------------------|------------------|----------|
| `TSBT_DATA_DIR`           | `data`           | The folder for the election data. |
| `TSBT_BIND`               | `127.0.0.1:8080` | The address and port of the station. |
| `TSBT_TOKEN_TTL_SECS`     | `120`            | The time that a voting code stays valid, in seconds. Use a value from 30 to 900. |
| `TSBT_SEAL_INTERVAL_SECS` | `10`             | The time between two saves of waiting votes, in seconds. |
| `TSBT_WEB_DIR`            | `frontend/dist`  | The folder of the built web panels. |
| `TSBT_CORE_SOCKET`        | `data/core.sock` | The private socket between the gateway and the core. |

## 7. Limits of the development version

- The four PBFT nodes run on one computer.
- The final system will use dedicated hardware units. These units will work offline and
  will connect only through cables. This hardware is not part of this version.
- Fingerprint and iris checks are not part of this version.
