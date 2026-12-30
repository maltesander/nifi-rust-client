# nifictl

[![CI](https://github.com/maltesander/nifi-rust-client/actions/workflows/ci.yml/badge.svg)](https://github.com/maltesander/nifi-rust-client/actions/workflows/ci.yml)
[![Crates.io](https://img.shields.io/crates/v/nifictl.svg)](https://crates.io/crates/nifictl)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](https://github.com/maltesander/nifi-rust-client/blob/main/LICENSE)
![MSRV: 1.88](https://img.shields.io/badge/MSRV-1.88-blue.svg)

A command-line tool for [Apache NiFi](https://nifi.apache.org) 2.x. Almost every endpoint of the NiFi
REST API is a subcommand, and there are shortcuts for everyday tasks. One binary works with all
[supported NiFi versions](https://github.com/maltesander/nifi-rust-client#supported-nifi-versions).

```bash
cargo install nifictl
```

## First steps

Describe your server in `~/.nifictl/config.toml`:

```toml
current_context = "local"

[[contexts]]
name = "local"
url = "https://localhost:8443"
insecure = true                  # accept any certificate, for development only

[contexts.auth]
type = "password"
username = "admin"
password_env = "NIFI_PASSWORD"   # name of the variable, not the password
```

Then log in and look around:

```bash
nifictl login                    # asks for the password if NIFI_PASSWORD is not set
nifictl status
nifictl flow search-cluster --q "my processor"
nifictl processors get-processor <id>
```

For servers with a token, client certificates or their own CA, and for the order in which flags,
variables and contexts apply, see [Configuration](https://github.com/maltesander/nifi-rust-client/blob/main/crates/nifictl/docs/configuration.md).

## Everyday commands

| Command | What it does |
|---|---|
| `nifictl login`, `logout`, `status` | Log in, revoke the token, show the server |
| `nifictl config use-context <name>` | Switch to another server. `--context <name>` does it for one command. |
| `nifictl ops start-pg <pg-id>`, `stop-pg <pg-id>` | Start or stop everything in a process group |
| `nifictl ops enable-services <pg-id>`, `disable-services <pg-id>` | The same for controller services |
| `nifictl flow export <pg-id> --output-file flow.json` | Save a flow definition |
| `nifictl flow import <parent-pg-id> flow.json --name <name>` | Create a process group from it |
| `nifictl flow replace <pg-id> flow.json --stop-first` | Overwrite a process group with it |

[Moving flows](https://github.com/maltesander/nifi-rust-client/blob/main/crates/nifictl/docs/commands.md#moving-flows-between-nifi-instances) explains what happens to running
components and parameter contexts.

Everything else follows NiFi's API: `nifictl <resource> <command>`. `--help` lists the commands of a
resource and the arguments of a command. Request bodies come from `--body` or `--body-file`:

```bash
nifictl processors --help
nifictl processors update-processor <id> --body-file processor.json
nifictl controller-services get-controller-service <id>
```

A command that the server is too old for fails with a message that names the versions that have it.

## Useful flags

| Flag | Effect |
|---|---|
| `--wait` | Return when the change is done, not when NiFi has accepted it. The limit is `--wait-timeout`, 30 seconds by default. [Which commands support it](https://github.com/maltesander/nifi-rust-client/blob/main/crates/nifictl/docs/commands.md#waiting) |
| `--dry-run` | Print the request and send nothing |
| `-y`, `--yes` | Do not ask before deleting, stopping or replacing. Needed in scripts. |
| `-o json`, `json-compact`, `yaml`, `raw` | Output format. The default is a table in a terminal and JSON in a pipe. |
| `-v` | Log more, up to `-vvv` |

```bash
nifictl ops stop-pg <pg-id> --wait --yes
nifictl processors get-processor <id> | jq '.component.name'
nifictl --dry-run ops stop-pg <pg-id>
```

## In scripts

- Set `NIFI_URL`, `NIFI_USERNAME` and `NIFI_PASSWORD` (or `NIFI_TOKEN`), or use a context.
- `nifictl` logs in again by itself when the token has expired and it knows the password.
- Errors go to stderr, results to stdout.

| Exit code | Meaning |
|---|---|
| 0 | Success |
| 1 | Any other error |
| 2 | Invalid config file or command line |
| 3 | File or terminal I/O error |
| 4 | Not logged in (HTTP 401) |
| 5 | Missing permission (HTTP 403) |
| 6 | Not found (HTTP 404) |
| 7 | Conflict (HTTP 409), for example an outdated revision |

## Shell completions

```bash
nifictl completions bash > ~/.bash_completion.d/nifictl
nifictl completions zsh > ~/.zfunc/_nifictl
nifictl completions fish > ~/.config/fish/completions/nifictl.fish
```

Run this again after you upgrade `nifictl`.

## More

- [Configuration](https://github.com/maltesander/nifi-rust-client/blob/main/crates/nifictl/docs/configuration.md): contexts, login types, precedence, tokens
- [Commands](https://github.com/maltesander/nifi-rust-client/blob/main/crates/nifictl/docs/commands.md): waiting, moving flows, dry runs, confirmations
- [UPGRADING.md](https://github.com/maltesander/nifi-rust-client/blob/main/UPGRADING.md)
- [`nifi-rust-client`](https://crates.io/crates/nifi-rust-client), the library behind it

## License

Apache-2.0
