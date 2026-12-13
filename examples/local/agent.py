import os

from langchain_core.messages import AIMessage
from langchain_azure_ai.agents.hosting import ResponsesHostServer
from langgraph.graph import StateGraph, MessagesState, START, END


def _text(content) -> str:
    """Message content can be a string or a list of content blocks."""
    if isinstance(content, str):
        return content
    return "".join(
        b.get("text", "") if isinstance(b, dict) else str(b) for b in content
    )


def echo(state: MessagesState):
    last = state["messages"][-1]
    return {"messages": [AIMessage(content=f"Echo: {_text(last.content)}")]}


builder = StateGraph(MessagesState)
builder.add_node("echo", echo)
builder.add_edge(START, "echo")
builder.add_edge("echo", END)

graph = builder.compile()
graph.name = "echo-agent"

if __name__ == "__main__":
    ResponsesHostServer(graph).run(port=int(os.environ.get("PORT", "8088")))
