# Hexe — Product Brief

> Draft. Items marked **Open** are not decided yet.

## 1. What Hexe is

Hexe is a complete agentic development environment (ADE) for the desktop. It covers the whole cycle of building software with AI agents: planning the work, doing it with agents, and reviewing the result. The goal is one complete product made of focused modules that share the same projects, tasks and agents, the way JetBrains used to offer a full suite of tools.

**Hexe** is the product. Each module has its own name:

| Module | What it does | Status |
|--------|--------------|--------|
| **Hexe Code** | Work with coding agents on a project: start them, watch them, steer them. | First goal |
| **Hexe Factory** | The software factory: workers, automations, gates and scorers. A worker is an agent set up in the factory: its role, its model and its instructions. See Open questions. | Next |
| **Hexe Boards** | Plan the work: boards, tasks and users, in the style of Jira. Hexe serves the boards itself. | Planned |
| **Hexe Flow** | Automations built on agents, in the style of n8n but made for Hexe. | Planned |
| **Hexe Review** | Code review of your own and your agents' changes, and of other people's code, such as their pull requests. | Planned |

More modules can join later. See [ARCHITECTURE.md](ARCHITECTURE.md) for how modules are built.

Under the modules, **Hexe Runner** runs the agents and hosts the modules on the user's machine. See section 5.

## 2. Who it is for

Solo developers and small teams.

## 3. How the modules work together

The value of the suite is in the links between the modules:

- **Boards and Code.** A task can say which agent may pick it up. Agents in Hexe Code pick tasks from a board, also automatically.
- **Flow and everything.** A flow starts on a trigger and acts on the other modules. Triggers include pull request events, a schedule and a received email. The full list of triggers and actions is designed when work on Hexe Flow starts. **Open:** Hexe Factory can replace or reshape Hexe Flow. See Open questions.
- **Review and the rest.** Review takes changes from Hexe Code sessions and from other people's pull requests. **Open:** how a review links to its task in Boards.

## 4. Agents

- **First: Claude Code**, through the Claude Agent SDK, so users can work with their Claude subscription. The SDK runs the unmodified Claude Code binary. Hexe does not imitate or replace Claude Code.
- **Next: Codex.**
- Hexe Runner has one adapter per agent, so more agents can be added later.
- An agent always uses the sign-in of the user who started it. Hexe never sends agent sign-ins or subscription tokens anywhere.

## 5. Hexe Runner

Hexe Runner (`hexe-runner`) is the process that does the work. It is not a module. It runs the agents on the machine where the agent CLIs are installed and signed in, and it hosts the modules: Hexe Code first, then Hexe Factory.

- **Ships with the app.** The desktop app starts the local runner when none is running. A setting, **Keep Hexe Runner running after the app closes**, keeps it running in the background. Off by default: the runner stops when the app closes.
- **Local only, for now.** The app talks to the runner over a local socket that only the user's account can open. The runner does not listen on a network port.
- **Users.** A runner belongs to one person, or it serves several users who sign in. Every user's agents use that user's own sign-in. The local runner serves the signed-in user of the computer.
- **Remote runners later.** The same runner can later run on another machine, such as a build box, a VM or a teammate's laptop. The Remote Runners project covers this.

## 6. Product shape

- **One desktop app.** A narrow rail switches between the modules. Each module has its own sidebar and main pane.
- **Local first.** Hexe Runner runs on the user's machine, next to the user's files and processes.
- **Shared when needed.** Later, a board or a factory can be shared by a team. **Open:** how. See Open questions.
- **Platforms.** macOS, Linux and Windows.
- **Built with** Rust and GPUI.
- **License.** Apache-2.0, for now.

## 7. Roadmap

Modules come in this order: **Hexe Code**, then **Hexe Factory**, then **Hexe Boards**.

1. **First goal.** Hexe Runner and Hexe Code: start one Claude Code session on a local project and see its output live, then a simple, usable Hexe Code.
2. **Next.** Hexe Factory. **Open:** its first milestone and scope.
3. **Then.** Hexe Boards.
4. **Later.** Codex support, Hexe Flow, Hexe Review, Hexe CLI and remote runners. **Open:** order and scope, and whether Hexe Factory replaces Hexe Flow.

## 8. Non-goals

- Hexe Boards does not connect to external trackers such as Jira or Linear.

## 9. Open questions

1. **Business model.** Not decided yet. A shared server for teams can support paid subscriptions.
2. **Software factory.** Hexe holds the configuration of a software factory: agents, automations, gates that wait for a person, and scorers that grade the results. Hexe Runner hosts it, next to Hexe Code. This can replace Hexe Flow or change it into the module that edits and runs the factory. To validate the idea, build one flow end to end: a task in Hexe Boards, a Hexe Code agent implements it, a gate in Hexe Review approves it.
3. **Open Factory Spec.** The [Open Factory Spec](https://www.warp.dev/open-source/open-factory-spec) (OFS) describes a software factory as files in a repository. It is at version 0.1 and Warp maintains it. **Decided:** Hexe has its own factory model. It keeps the ideas of OFS and reuses the solutions OFS has for the hard parts, but it does not follow the OFS format. **Open:** whether Hexe imports or exports OFS files.
4. **Sharing with a team.** **Decided:** agents run in Hexe Runners, on the machines where they are installed and signed in. **Open:** what holds shared data such as boards and a team's factory. Options include a server per module, several servers, or one shared server. Decide this before the team features.
5. **Claude subscriptions.** Check the current Anthropic terms for products built on the Claude Agent SDK. They can require API keys instead of a Claude subscription, mainly when one runner runs agents for more than one person. Hexe Runner keeps one sign-in per user, but the terms still decide what is allowed. The answer can change section 4.
6. **Hexe CLI.** A command-line client made for agents, with fixed arguments, a fixed output and fixed exit codes. It is postponed until the modules need it. **Open:** when it comes back and what it covers first.
