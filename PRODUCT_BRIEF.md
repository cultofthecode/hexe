# Hexe — Product Brief

> Draft. Items marked **Open** are not decided yet.

## 1. What Hexe is

Hexe is an agentic development environment (ADE) for the desktop, and a family of modules that run and coordinate AI agents. The goal is one focused product first, built with the rest of the family in mind.

**Hexe** is the product. Its parts:

| Part | What it does | Status |
|------|--------------|--------|
| **Hexe Runner** | Runs the agent subscriptions installed on a machine (Claude Code, later Codex) through one interface. Every other part uses it to run agents. | Now |
| **Hexe Code** | A module in the desktop app: work with coding agents on a project. Start them, watch them, steer them. | Now |
| **Hexe Factory** | A software factory based on the [Open Factory Spec](https://www.warp.dev/open-source/open-factory-spec): workers, stages, gates that wait for a person, and scorers. It reacts to events such as a new issue, a new pull request or a mention. You configure it from the desktop app. | Later |
| **Hexe Boards** | Boards and tasks, in the style of Jira. A team shares one instance with many users. The desktop app can connect to several instances. | Later |
| **Hexe Flows** | Automations in the style of n8n, with a strong focus on AI. They are not about code: if X happens, do Y, for example send a message on Slack. | Later |
| **Hexe Bots** | Bots that answer and act where people talk, as a replacement for Grok Bot. | Later |
| **Hexe Review** | Code review of your own and your agents' changes, and of other people's pull requests. | Later |

## 2. Who it is for

Solo developers and small teams.

## 3. Hexe Runner

Hexe Runner (`hexe-runner`) runs agents on the machine where the agent CLIs are installed and signed in.

- **One interface for every agent.** One adapter per agent. First Claude Code, through the Claude Agent SDK, so users can work with their Claude subscription. The SDK runs the unmodified Claude Code binary. Hexe does not imitate or replace Claude Code. Codex comes next.
- **The user's own sign-in.** An agent always uses the sign-in of the user who started it. Hexe never sends agent sign-ins or subscription tokens anywhere.
- **Ships with the app.** The desktop app starts the local runner when none is running. A setting, **Keep Hexe Runner running after the app closes**, keeps it running in the background. It is off by default.
- **Local only, for now.** The app talks to the runner over a local socket that only the user's account can open. The runner does not listen on a network port.
- **Agents only.** The runner holds no module logic. Hexe Code uses it now. Later modules (Factory, Flows, Bots) use it too, also when they run on a server.

## 4. Hexe Code

The first module and the first step of the ADE.

1. Start one Claude Code session on a local project and see its output live.
2. Then grow it into a simple, usable Hexe Code.

## 5. Product shape

- **One desktop app.** A narrow rail switches between the modules. Each module has its own sidebar and main pane.
- **Local first.** Hexe Runner runs on the user's machine, next to the user's files and processes.
- **Services later.** Later modules can run as services, on a server or on your own machine. A service runs the same way in both places: the same binary, the same configuration, the same steps. There is no special local mode. The desktop app will connect to several services and runners.
- **Platforms.** macOS and Linux. Windows is not planned for now.
- **Built with** Rust, GPUI and [rustcn](https://github.com/cultoftheai/rustcn), our component library for GPUI.
- **License.** Apache-2.0, for now.

## 6. Roadmap

1. **Now.** Hexe Runner and Hexe Code.
2. **Later.** Hexe Factory, Hexe Boards, Hexe Flows, Hexe Bots, Hexe Review, Codex support, runners on other machines and a command-line client. **Open:** order and scope.

## 7. Non-goals

- Hexe Boards does not connect to external trackers such as Jira or Linear.

## 8. Deferred decisions

These are open on purpose. Decide each one when the work that needs it starts.

1. **Business model.** A shared server for teams can support paid subscriptions.
2. **Services.** How the later modules are built and hosted: one server, a server per module, and where shared data such as boards lives. Decide with the first service.
3. **Hexe Factory.** Where it runs (a server, your machine, or both), how its gates and events work, and how the desktop app configures it. **Decided:** Hexe has its own factory model. It keeps the ideas of the Open Factory Spec and reuses its solutions for the hard parts, but it does not follow the OFS format. **Open:** whether Hexe imports or exports OFS files.
4. **Claude subscriptions.** Check the current Anthropic terms for products built on the Claude Agent SDK. They can require API keys instead of a Claude subscription, mainly when one runner runs agents for more than one person. The answer can change section 3.
5. **Runners on other machines.** How a runner on a build box, a VM or a teammate's laptop connects, signs in and serves several users.
6. **Command-line client.** A client made for agents, with fixed arguments, a fixed output and fixed exit codes. When it comes back and what it covers first.
