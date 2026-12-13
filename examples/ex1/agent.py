from fastapi import FastAPI
from langgraph.graph import StateGraph, START, END
from typing import TypedDict

app = FastAPI()

class State(TypedDict):
    message: str

def agent(state: State):
    return {"message": f"Agent received: {state['message']}"}

graph = StateGraph(State)
graph.add_node("agent", agent)
graph.add_edge(START, "agent")
graph.add_edge("agent", END)
agent_graph = graph.compile()

@app.get("/ping")
def ping():
    return {"status": "Healthy"}

@app.post("/invocations")
async def invoke(state: State):
    return agent_graph.invoke(state)
