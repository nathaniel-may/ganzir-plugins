---
kind: story
parents: [trustworthy-for-people]
related: []
evidence: []
---

# I can quiet the application before the OS suspends

Someone leaves a sync client running on a laptop they're about to carry to a train. Someone else runs an overnight batch job on a desktop that sleeps when idle. Some systems, macOS among them, wake for short periods while asleep, and each time the application would pick its work back up. They want to be able to say, “Before the machine goes to sleep, I can have the application finish what it's in the middle of and start nothing else. Then a brief wake doesn't spend my battery, my network or my AI tokens on work that the next sleep cuts off.”

## Scope

Quieting an application that keeps running, and being told when every handler has heard about the suspend and the open holds have closed.

## Unsupported shapes

- Keeping the machine awake until the application is quiet. If the OS sleeps first, the work still in flight is cut off.
- Going quiet with no one asking. The application sends a Request when it wants to go quiet.
- Giving up on going quiet. Once it's asked for, the only other way out is to stop the application, which it can do by itself when it's told what is holding it up.
- Staying quiet across a restart.

## Product

- [Suspend settles after confirmation and holds](../product/suspend-waits-for-participants.md)
- [Suspend by Request](../product/suspend-by-request.md)
- [Status reports what it waits for](../product/status-reports-what-it-waits-for.md)
