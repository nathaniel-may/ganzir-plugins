---
kind: story
parents: [trustworthy-for-people]
related: []
evidence: []
---

# Resuming carries no risk

Someone quieted a photo uploader before a flight and opens the machine again in another city, on another network. Someone else stopped a nightly import from starting new batches for a day while the database it writes to was moved. The connections the application had are dead, and some of what it was waiting for has changed. They want to be able to say, “I can resume without thinking about it. The application works out where it got to before it starts anything new, so nothing is lost and nothing is done twice.”

## Scope

Going from quiet back to running in the same run of the application, however long it was quiet and whether or not the machine slept. A resume asked for while a hold is open waits for settlement.

## Unsupported shapes

- Work whose own code can't tell where it got to. The plugin says when to recover, and each part of the application recovers its own work. A part that doesn't can still lose or repeat work.
- One part of the application waiting for another to finish recovering. Each starts new work when its own recovery is done.
- The same safety after a sleep nobody quieted the application for. It recovers once it notices the sleep, and work can start before that.
- A restart, which begins a new run rather than resuming the old one.

## Product

- [Resume recovers first](../product/resume-recovers-first.md)
- [Recovery triggers and step](../product/recovery-triggers-and-step.md)
