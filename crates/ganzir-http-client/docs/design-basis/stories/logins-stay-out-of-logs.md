---
kind: story
parents: [trustworthy-for-people]
related: []
evidence: []
---

# I can integrate with authenticated endpoints of any shape without credentials leaking into logs

Someone runs the website of a small shop. It takes payments through one service, which wants a token in a header. It looks up addresses with a second, which wants a key in the query, and keeps photos with a third, which wants every request signed. The logs go to a service that the whole team can search, and when an order fails, whoever is on call pastes the log into a chat. They want to be able to say, “Each service gets its login the way it asks for it, and I never have to check a log for a key before I show it to someone.”

## Scope

Adding a login to a request in whatever form a service wants it, and everything the plugin prints, records or reports about that request. It also covers where a login goes when a service redirects.

## Unsupported shapes

- Hiding a login that a service repeats, once the application takes it out of the answer and logs it.
- Recognising a login that the application wrote into an address, a purpose or a header's name.
- Looking after a login before the application loads it, or keeping it from code in the same process.
- Getting a login for the first time, such as asking a person to sign in. The application does that, and gives the plugin the result.

## Product

- [Logins are named in Messages and completed in the adapter](../product/logins-are-named-in-messages.md)
- [The plugin shows only what it knows is safe](../product/shows-only-what-is-safe.md)
- [A redirect is followed by a new Request](../product/a-redirect-is-followed-by-a-new-request.md)
