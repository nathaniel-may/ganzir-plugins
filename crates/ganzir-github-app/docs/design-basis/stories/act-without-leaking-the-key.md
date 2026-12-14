---
kind: story
parents: [trustworthy-for-people]
related: []
evidence: []
---

# I can let the application act on GitHub without leaking the key

Someone runs a release bot for the thirty repositories their team looks after. To let it work they created a GitHub App, and they gave the bot the App's private key. Anyone who gets that key can do whatever the App can do, in every one of those repositories, until somebody notices and deletes it. The bot's logs go to a service the whole company can search, and when something breaks they paste the error into a chat or ask a coding agent to look into it. They want to be able to say, “The bot does its job on GitHub, and I can share its logs and errors with anyone, or let an agent read them, because the key is never in there.”

## Scope

The App's private key, and the short-lived credentials made from it, while the application has them: what it prints, logs or reports, and what it gives an agent.

## Unsupported shapes

- Looking after the key before the application loads it. An agent that can read the key's file has the key.
- Keeping the key from code inside the application, or from anyone who can read its memory.
- Hiding a credential the application itself chooses to print or hand over.
- Watching what a networking library the application brings in writes to its logs.
- Recognising a credential that the application never gave or described, in text that GitHub sends back.
- Swapping the key while the application runs.

## Product

- [Credentials stay out of output](../product/credentials-stay-out-of-output.md)
- [Fresh tokens are checked](../product/fresh-tokens-are-checked.md)
