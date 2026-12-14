---
kind: story
parents: [real-work-done-right]
related: []
evidence: []
---

# When a connection drops, my application can act on what may have happened

Someone is building an application that a nurse uses to book home visits, on a tablet that loses its signal in every stairwell. A booking that is sent twice sends two nurses. One that is lost sends none. When the connection drops in the middle, the application has to choose between sending the booking again and looking it up first. They want to be able to say, “My application knows whether the booking can't have arrived, or may have. It never has to guess, and nothing is sent again behind its back.”

## Scope

What the application is told about whether a request arrived, when the connection drops, the time runs out, the request is canceled or the application stops.

## Unsupported shapes

- Finding out what the service did with a request it may have received. Only the service knows, and how to ask it is different for each one.
- Sending again. The application decides whether and when.
- Remembering a request across a restart. The application keeps its own record of what it was about to do.
- Telling apart what came between, such as a proxy that sends a request twice.

## Product

- [The answer says what is known](../product/the-answer-says-what-is-known.md)
- [One Request is one exchange](../product/one-request-is-one-exchange.md)
- [A change that was sent is waited for](../product/a-sent-change-is-waited-for.md)
