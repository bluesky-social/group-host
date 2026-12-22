---
default: patch
---

# MCP clients sign in through atproto-server's MCP issuer

The MCP server's OAuth server at `/mcp` is now atproto-server's MCP issuer, its connections and the requests waiting on the console's approval page kept in atproto-sqlite's tables, and `tools/list` and `tools/call` are answered by atproto-server's MCP tools. An MCP client connected before is refused at its next call and authorizes again, as it does when a token is refused, and the member approves it once more on the console; clients registered before keep their client IDs. A client may now revoke its tokens at `/mcp/revoke` and bind them to a DPoP key; a refresh token used a second time, or a code tried wrongly, ends its connection; a request naming another `resource` is sent back `invalid_target`; a client metadata document must say `token_endpoint_auth_method` `none`; each tool is listed with MCP's hints; and a refused token's `WWW-Authenticate` names `Bearer` and `DPoP`. A request waiting on the approval page as the host is upgraded must be asked again.
