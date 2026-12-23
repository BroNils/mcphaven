# Behind a reverse proxy

mcphaven listens on `127.0.0.1:3220`. Whatever stands in front of it has to do four things:

- **HTTPS**, and the address must be the one in `MCPHAVEN_PUBLIC_URL`.
- **Pass answers on at once.** Tools report their progress while they work, and may work for a long time. No buffering, and at least an hour before giving up.
- **Keep addresses out of the logs.** They can contain a key.
- **Allow requests of 32 MB**, for tools that take files.

## nginx

[`deploy/nginx.conf.example`](../deploy/nginx.conf.example) is a complete site, which also limits attempts to sign in.

## Caddy

Caddy recognizes event streams by itself and does not write requests to its log unless asked. Requests that fail are an exception, which `exclude` takes care of.

```
{
	log {
		exclude http.log.error
	}
}

mcp.example.com {
	reverse_proxy 127.0.0.1:3220
}
```

## Traefik

Traefik passes streams on at once and has no access log unless asked. If you have one, drop the path with `accesslog.fields.names.RequestPath=drop`. Save this as `compose.override.yml` next to `compose.yml`, with the names of your network, entry point and certificate resolver:

```yaml
services:
  haven:
    networks: [traefik]
    labels:
      traefik.enable: "true"
      traefik.docker.network: traefik
      traefik.http.routers.mcphaven.rule: Host(`mcp.example.com`)
      traefik.http.routers.mcphaven.entrypoints: websecure
      traefik.http.routers.mcphaven.tls.certresolver: letsencrypt
      traefik.http.services.mcphaven.loadbalancer.server.port: "8080"

networks:
  traefik:
    external: true
```

## Cloudflare

Set the DNS record to “DNS only”. Bot Fight Mode, which many zones have switched on, challenges requests from data centers. That blocks cloud sessions and also login servers, which look up `/oauth/client.json` before they show their login page.
