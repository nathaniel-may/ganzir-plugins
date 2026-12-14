---
kind: story
parents: [mechanism-not-policy]
related: []
evidence: []
---

# Anything I can express in HTTP, I can do here, my way

Someone looks after the computers of a small town's library. They direct an agent that is building an application to keep the catalogue in step with three others: one wants a method that no HTTP library has a function for, one is reached through the town's proxy, and one has a certificate that the town signed itself. Every HTTP wrapper they tried had left out the one thing they needed. They want to be able to say, “If HTTP lets me say it, I can say it here, with the client, the certificates, the proxy and the limits I choose. I never have to work around the plugin.”

## Scope

What an application can send and read, and what it can choose about how its requests travel.

## Unsupported shapes

- Streams, for now. A body is sent and read whole, in memory, so an endless answer, such as a feed of events, never finishes.
- Being a server. The plugin only makes requests.
- Leaving HTTP for another protocol, such as a WebSocket.
- Reading what comes around an answer, such as trailers after the body or an early hint before the status.
- Choosing a different client for one Request. The application adds another HTTP plugin, with a login type of its own, for that.

## Product

- [One Request is one exchange](../product/one-request-is-one-exchange.md)
- [A redirect is followed by a new Request](../product/a-redirect-is-followed-by-a-new-request.md)
- [The client is the application's](../product/the-client-is-the-applications.md)
- [Every Request has limits](../product/every-request-has-limits.md)
