# One-off workflow guide: a local proxy in front of a CLI

Read this only while a task of this shape is under way: the user asked for a local proxy (for example a local Codex CLI proxy) that another tool can find and use. It is a recipe for the shape of the work, not a script. **This guide does not install, start or configure anything, and its example is an example: do not build it unless the user asked for it.** Every step still goes through the tools and confirmations the user already has.

## Shape of the task

1. **Prepare**: find out what exists. Which CLI, which version, where its config lives, which port is free, which upstream it should talk to. Read, do not guess; do not install anything yet. Inspecting local files and the local environment is fine; fetching anything from the network is not part of this step.
2. **Configure**: write the smallest configuration that makes step 3 possible. Keep secrets out of the conversation and out of the configuration file the user did not ask for; a key goes where the CLI keeps keys, never into chat.
3. **Start**: start the proxy as a job the runtime supervises, in the foreground first, and read its first lines of output before going on. Never start it detached and never assume it started because the command returned. Installing or downloading anything is also a real network action: it needs the user's go-ahead first, the same as step 4.
4. **Verify**: from the consumer's side. Can the tool that needs the proxy find it (index, config, discovery)? Can it read through it? Make one real request through the proxy and look at the answer. A started process is not a working proxy. **A real request that leaves the machine, or that may be billed (an upstream model call, a paid API, a login that spends a quota), needs the user's explicit go-ahead first, each time**: say what will be sent, to which upstream and what it may cost, and wait. A local-only check (the process answers on its port, the config parses) does not.
5. **Wrap up**: stop what you started unless the user asked it to stay up, remove what you created that was only for verification, and report: what runs now, where its config is, how to stop it, what was not verified.

## Keeping the thread across compression

- When the task is under way, keep a memo that names this guide by its URI (`timem://skills/timem-aboutme/guides/local-proxy-workflow.md`), the step you are on, the paths and ports you chose, and the acceptance check. The runtime re-provides the memo after compression; the memo is where the thread lives, not this guide, and the URI in it is how you find the recipe again.
- After a compression, re-read the memo and verify the state you can verify (is the process up, does the config still exist) before continuing; do not trust a remembered step.
- This guide itself is read on demand. If you need it again after a compression, read it again by path; it is not kept in your context for you.

## Finishing

- When the task is done and reported, delete the memo. A finished workflow is not a standing instruction; nothing of this guide stays resident.
- If the user stops the task, say what was left running and where, and stop only what you started.

## Not this guide

- Changing your own endpoints, reasoning level or timers is in the parent `SKILL.md`; a proxy is not an endpoint.
- Connecting an external bot is in the parent `SKILL.md` (`飞书连接引导`).
