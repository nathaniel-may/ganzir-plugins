---
kind: story
parents: [mechanism-not-policy]
related: []
evidence: []
---

# I decide what suspending means for my application

Someone directs an agent that is building a render farm's controller. Pressing a key at the terminal should quiet it, finished frames should be saved before it counts as quiet, and license seats should be claimed again when it comes back. Their next project is a home server that should go quiet when its host is about to sleep, or when the house runs on battery. They want to be able to say, “I choose what sets it off, what has to finish first and what happens when it comes back. My agent builds that from parts that already work, and I don't have to accept somebody else's idea of a pause.”

## Scope

Choosing what triggers a suspend, a resume and a recovery, what must finish before the application counts as quiet, what recovery does, what the person at the terminal is told, and what to do when something takes too long to finish.

## Unsupported shapes

- Ready-made input or output, including operating system hooks. The application brings its own.
- A trigger that overrides work still finishing.
- Several triggers that each keep the application quiet until all of them let go. One resume ends the suspend for everyone.
- Changing participation while the application runs. The work that needs to settle can vary with each suspend.

## Product

- [Suspend settles after confirmation and holds](../product/suspend-waits-for-participants.md)
- [Suspend by Request](../product/suspend-by-request.md)
- [Recovery triggers and step](../product/recovery-triggers-and-step.md)
- [Preflight checks each plugin’s suspend decision](../product/participants-from-the-roster.md)
- [Status reports what it waits for](../product/status-reports-what-it-waits-for.md)
