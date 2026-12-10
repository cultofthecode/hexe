# Hexe — Product Brief

> Draft. Items marked **Open** are not decided yet.

## 1. What Hexe is

Hexe is a complete agentic development environment (ADE) for the desktop. It covers the whole cycle of building software with AI agents: planning the work, doing it with agents, and reviewing the result. The goal is one complete product made of focused modules that share the same projects, tasks and agents, the way JetBrains used to offer a full suite of tools.

**Hexe** is the product. Each module has its own name:

| Module | What it does | Status |
|--------|--------------|--------|
| **Hexe Code** | Work with coding agents on a project: start them, watch them, steer them. | First goal |
| **Hexe Boards** | Plan the work: boards, tasks and users, in the style of Jira. Hexe serves the boards itself. | Planned |
| **Hexe Flow** | Automations built on agents, in the style of n8n but made for Hexe. | Planned |
| **Hexe Review** | Code review of your own and your agents' changes, and of other people's code, such as their pull requests. | Planned |

More modules can join later. See [ARCHITECTURE.md](ARCHITECTURE.md) for how modules are built.

## 2. Who it is for

Solo developers and small teams.

## 3. How the modules work together

The value of the suite is in the links between the modules:

- **Boards and Code.** A task can say which agent may pick it up. Agents in Hexe Code pick tasks from a board, also automatically.
- **Flow and everything.** A flow starts on a trigger and acts on the other modules. Triggers include pull request events, a schedule and a received email. The full list of triggers and actions is designed when work on Hexe Flow starts. **Open:** a software factory on the server can replace or reshape Hexe Flow. See Open questions.
- **Review and the rest.** Review takes changes from Hexe Code sessions and from other people's pull requests. **Open:** how a review links to its task in Boards.

## 4. Agents

- **First: Claude Code**, through the Claude Agent SDK, so users can work with their Claude subscription. The SDK runs the unmodified Claude Code binary. Hexe does not imitate or replace Claude Code.
- **Next: Codex.**
- Hexe Code is built so that more agents can be added later.

## 5. Product shape

- **One desktop app.** A narrow rail switches between the modules. Each module has its own sidebar and main pane.
- **Local first.** The app starts a Hexe server on the user's machine when none is running. Hexe Code runs there, next to the user's files and processes.
- **Shared when needed.** A board can live on the local server or on a remote Hexe server shared by a team. The client can connect to several servers at once.
- **Users and access.** The Boards server stores users and handles sign-in and access. Details come later.
- **Platforms.** macOS, Linux and Windows.
- **Built with** Rust and GPUI.
- **License.** Apache-2.0, for now.

## 6. Roadmap

1. **First milestone.** In Hexe Code, start one Claude Code session on a local project and see its output live.
2. **First goal.** A simple, usable Hexe Code. The structure is ready for more modules from the start.
3. **Next.** Codex support, then Hexe Boards, Hexe Flow and Hexe Review. **Open:** order and scope.

## 7. Non-goals

- Hexe Boards does not connect to external trackers such as Jira or Linear.

## 8. Open questions

1. **Business model.** Not decided yet. A shared server for teams can support paid subscriptions.
2. **Software factory.** The Hexe server holds the configuration of a software factory: agents, automations, gates that wait for a person, and scorers that grade the results. Every client edits it: the desktop app and Hexe CLI. The server is the center of Hexe, and the clients connect to it. This can replace Hexe Flow or change it into the module that edits and runs the factory. To validate the idea, build one flow end to end: a task in Hexe Boards, a Hexe Code agent implements it, a gate in Hexe Review approves it.
3. **Open Factory Spec.** The [Open Factory Spec](https://www.warp.dev/open-source/open-factory-spec) (OFS) describes a software factory as files in a repository. It is at version 0.1 and Warp maintains it. Proposal: Hexe has its own factory model based on the OFS concepts, and can import and export OFS files. Fields that only Hexe uses go under the `x-hexe` extension key. Then a change to OFS does not break Hexe.
4. **Where agents run for a team.** Today Hexe Code runs agents on the user's machine. A factory on a team server needs a place to run agents for the whole team: the server, remote machines or the machines of the team members. Decide this before the team features.
5. **Claude subscriptions on a shared server.** Check the current Anthropic terms for products built on the Claude Agent SDK. They can require API keys instead of a Claude subscription, mainly when one server runs agents for more than one person. The answer can change section 4.
