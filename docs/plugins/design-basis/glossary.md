# Glossary

Ganzir's terms are defined in [Ganzir's glossary](https://github.com/nathaniel-may/ganzir/blob/v0.5.0/docs/design-basis/glossary.md). Terms specific to these plugins are defined here, below this note. Add them here, not to Ganzir's glossary.

## Keeping secrets

**Login**:
What an application gives a plugin so that it can act for someone, such as a key or a password, and what the plugin makes or receives because of it, such as a token.
_Avoid_: account, user name

**Hiding rule**:
How an application tells a plugin what else is secret: given a text, it returns what may be shown of it.
_Avoid_: filter, sanitizer, scrubber

## Calling a web service

**Exchange**:
One request sent to one address, and what came back for it.
_Avoid_: round trip, call

**Origin**:
The scheme, host and port of an address, taken together. A login belongs to one origin.
_Avoid_: domain, site

**Purpose**:
A short text that an application gives a Request to say what it is for. It is shown wherever the Request is printed.
_Avoid_: description, label

## Acting on GitHub

**Installation**:
A GitHub account's grant that lets a GitHub App act on some or all of its repositories, with the permissions the account approved. An App has a separate installation for each account.
_Avoid_: install (as a noun), instance

**Installation token**:
A credential that lets whoever holds its text act within one installation, on the repositories and with the permissions it was minted for, until it expires.
_Avoid_: key (which is the App's), access key, password

**Mint**:
To have GitHub issue a new installation token.
_Avoid_: create, generate, fetch

**Fresh token**:
An installation token minted for a single request and checked against it, to be handed to something outside the application.
_Avoid_: new token, read token

**Permission set**:
The GitHub permissions one operation needs, each at a level such as read or write.
_Avoid_: scope, role

**Limited source**:
Something an application asks for installation tokens that refuses any request outside the repositories and permission sets it was given.
_Avoid_: scoped source, restricted client

## Suspending an application

**Suspend**:
To have a running application start nothing new and let its work in flight settle, until a resume. The application keeps running throughout.
_Avoid_: pause, sleep (when meaning the application)

**Resume**:
To end a suspend: the application recovers, and then starts new work again.
_Avoid_: wake, unpause, restart

**Host sleep**:
The machine or its operating system stopping the application's execution for a while, whether or not the application is suspended. Many operating systems call this suspending.
_Avoid_: suspend (when meaning the machine)

**Participant**:
A plugin that stops starting work on a suspend, tracks its in-flight work until it is quiet, and recovers its own work.
_Avoid_: member, subscriber

**Settle**:
Of a participant: to bring its work in flight to a point where being cut off does no harm. Each participant decides what that point is.
_Avoid_: drain (which is for Stopping), finish

**Recovery**:
Finding out what changed while the application wasn't looking, before acting on what it knew: the application's own step runs first, and then each participant checks its own work.
_Avoid_: resume (a resume includes a recovery, but a recovery can happen without one), restart
