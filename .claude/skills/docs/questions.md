# The questions each design page answers

In roughly the order a reader asks them. Start a page's context from its
list, and add what the facts raise. Keep a list to the design questions,
about four to seven: a question whose answer is a method, a lifetime or
an error goes to the reference, not to the design page. A page with no
list here gets one written the same way: what the thing is, what
problems shape it, then one question per mechanism.

## README.md (the overview)

1. What is a group host, and what does it do for a group that a PDS does
   for a person?
2. What are its pieces: the server, the console, the command, the MCP
   server, the atproto primitives, the lexicons?
3. Where does each kind of data live: the group's repo, its spaces, the
   members' own repos, the host's database?
4. Which design page answers what?
5. What is built, and what comes next?

## spaces.md

1. What problem do spaces solve for a group: private records written by
   many members on many PDSes, with one place deciding who reads and
   writes and finding what was written?
2. What spaces does a group have, and how does a policy of roles decide
   who reads and writes, including what the group itself, `publicRead`,
   and switched-off groups mean?
3. How are spaces made, changed and ended, and what stops someone
   granting more than they hold?
4. How does the host, as authority, give out credentials, keep the
   writer set, and tell syncers, and how does it take access back?
5. How does a page or app read a space through the host, and why does
   the index never decide access?
6. What does the host trust from other servers, and how does it keep
   members' DID documents from aiming it at its own network?
7. What happens when a space or group is deleted, and what stays with
   members?

## groups.md

1. What is a group on this host, as an atproto account, and what does
   starting one make (account, two spaces, starting records, first
   admins)?
2. Who may start a group, and how (founders, service auth or console,
   `provisionGroup` for apps)?
3. What does a group show, and to whom: strangers, signed-in people,
   members, admins, and how does it choose to be found (declaration,
   `getActorGroups`, no directory)?
4. How do the network and apps hear of it (firehose, relays,
   requestCrawl, what a late relay misses)?
5. How is a group named and reached: its address, a handle on its own
   domain, and being served at that domain?
6. How is a group switched off, back on, and deleted, and what's left
   afterwards (DID, recovery keys, members' data)?

## membership.md

1. What makes someone a member, and what is a role?
2. How does a group decide who may change roles and memberships without
   anyone giving away more than they hold?
3. How does someone get in?
4. How does an invite reach someone outside the group, and why does the
   host keep its own list?
5. What happens when someone leaves or is removed, and what do they
   keep?

## signing-in.md

1. A group has no password and no owner: who signs in as it, how, and
   what keeps an app from doing more than the member who let it in?
2. How does an app sign in as a group?
3. What does an approved app get, and how is it checked afterwards?
4. How does an app reach beyond the group's repo: its spaces, the host's
   own methods, and other services?
5. How does the console itself sign people in and act as the group?
6. How are grants seen and ended, and why are tokens stored while nonces
   aren't?

## moderation.md

1. Who moderates a group, and how does someone become a moderator?
2. How does a group mark content it can't edit, and who sees that mark?
3. What does the host itself do with a label, and what's left to apps?
4. How does a moderator know what needs a judgement, and keep track of
   what was done?
5. Who can raise something with the moderators, and what stops it being
   abused?
6. How does someone answer what was done to them, without learning who
   reported or judged them?
7. How does an app know what a group's own labels mean?

## mcp.md

1. What is an MCP client, and what may it do in a group? Which
   command is each tool the twin of?
2. How does it connect and sign in, and how is that kept apart from apps
   signing in as a group?
3. What are its tools, and how is each call decided?
4. How does a member see and disconnect one?
5. How long do an MCP client's tokens last, and what ends a connection?

## recovery.md

1. What could go wrong with a group's identity if the host failed or
   misbehaved?
2. What is a recovery key, and what may its holder do that the host
   cannot undo?
3. How are keys added, listed and removed?
4. What happens to recovery keys when a group moves to another host, and
   when it is deleted?

## moving.md

1. Why would a group move, and what has to move with it (identity, repo
   and files, the spaces it governs) and what stays (members' repos,
   spaces it only writes in)?
2. How does a group move from one host to another, and what keeps it
   whole on exactly one host at every step (who signs the PLC operation,
   what the new host checks, when it switches on)?
3. Who may move a group, and how can its stewards still take it back
   afterwards?
4. How does an existing atproto account become a group here, and how
   does that differ from a group move (consent by the account's server,
   missing files tolerated, handle and spaces)?
5. How is an account brought from the console and from the command, and
   what does the host hold meanwhile?
6. What happens when the host itself changes its address?
