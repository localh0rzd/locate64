# The Server listens on port 26464 by default

The Server's default `bind` is `127.0.0.1:26464`, not the `127.0.0.1:8080` it started with. Port 8080 is the port every dev server, proxy example and second web app reaches for first. On a desktop or a home server that also runs a Service (server-service), a clash would make the Server fail at boot, out of sight. 26464 lies in a block IANA lists as unassigned (26265–26485). It is below the Linux (32768+) and Windows (49152+) ephemeral ranges, so the OS never hands it to an outgoing connection, and it hints at "64". The address stays loopback: limiting the Server to localhost means binding to a loopback address, with no separate switch.

## Considered Options

- **Keep 8080**: rejected. It is the most likely port to be taken already.
- **6464**: rejected. Discord's local RPC uses 6463–6472.
- **A new port for `service install` only, with `serve` keeping 8080**: rejected. Two defaults for one program is one too many to remember.

## Consequences

The new default applies everywhere: the built-in default, the Docker image's `EXPOSE` and healthcheck, the compose and proxy examples, the systemd example, the docs and the test scripts. Seed files and `LOCATE64_BIND` values that name a port explicitly are unaffected. Installs that relied on the old default move to the new port, so the release notes must say so.
