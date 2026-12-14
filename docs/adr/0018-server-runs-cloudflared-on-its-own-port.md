# The Server runs cloudflared itself and gives it its own port

People want to open the web UI from outside without changing their firewall or router. A Cloudflare **Tunnel** does that, but it needs the `cloudflared` program running next to the Server. We let the Server start, supervise and stop `cloudflared`, given a tunnel token, and we ship the program inside every Docker image. `cloudflared` connects to a plain-HTTP port that only the Tunnel uses, on loopback.

## Considered Options

- **The user runs cloudflared, and we only document it** (as for Traefik, Caddy and nginx): rejected. It is the cheapest to build, but the user then has a second program to install, start at boot and watch, where a token is enough.
- **In Docker, a separate cloudflared container, or extra `-cloudflared` image variants**: rejected. A separate container is the usual Docker setup and updates on its own, but the Server could not run it, so Docker and bare metal would work differently. Variants would double the number of images. We accept a much larger plain image and the duty to raise the pinned version with our releases (Cloudflare supports a version for one year).
- **Let cloudflared connect to the normal port**: rejected. That port serves HTTPS with a self-signed certificate by default, and it would have to trust loopback as a proxy, which also lets loopback name a User through the trusted auth header.
- **Trust Cloudflare's plain email header**: rejected. Any local process that reaches the port could forge it. The Server verifies the signed Cloudflare Access token instead.

## Consequences

- The tunnel port may trust exactly what a Tunnel sends: the client address in `CF-Connecting-IP`. It ignores the trusted auth header and `X-Forwarded-For`.
- With Cloudflare Access configured, the tunnel port refuses every request without a valid Access token, so a mistake in Cloudflare's dashboard does not expose the Server. Cloudflare Access is optional, and locate64's own sign-in always works beside it.
- The local address is typed into Cloudflare's dashboard, so the tunnel port needs a fixed default and changing that default later breaks existing Tunnels.
- A Tunnel that fails never stops the Server.
- Only named tunnels are supported. Quick tunnels change their address on every start and do not carry event streams.
