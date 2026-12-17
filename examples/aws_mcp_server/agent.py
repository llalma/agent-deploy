from mcp.server import MCPServer
from starlette.requests import Request
from starlette.responses import JSONResponse

mcp = MCPServer()


@mcp.tool()
def say_hello(name: str) -> str:
    """Return a friendly greeting."""
    return f"Hello, {name}!"


# Recommended health check endpoint for AgentCore Runtime
@mcp.custom_route("/ping", methods=["GET"])
async def ping(request: Request) -> JSONResponse:
    return JSONResponse({"status": "Healthy"})


if __name__ == "__main__":
    mcp.run(
        transport="streamable-http",
        host="0.0.0.0",
        port=8000,
        stateless_http=True,
    )
