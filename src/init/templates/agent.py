import os

import boto3
from fastapi import FastAPI, Request
from langgraph.graph import StateGraph, START, END
from typing import TypedDict
import uvicorn
from langgraph_checkpoint_aws import AgentCoreMemorySaver

print("starting")

app = FastAPI()

class State(TypedDict):
    message: str

# AWS_REGION should match platform_config.region in agent.yaml
region = os.environ.get("AWS_REGION", "ap-southeast-2")
bedrock = boto3.client("bedrock-runtime", region_name=region)

def agent(state: State):
    # Set from the `primary` entry under `models` in agent.yaml
    response = bedrock.converse(
        modelId=os.environ["MODEL_PRIMARY"],
        messages=[{"role": "user", "content": [{"text": state["message"]}]}],
    )
    return {"message": response["output"]["message"]["content"][0]["text"]}

graph = StateGraph(State)
graph.add_node("agent", agent)
graph.add_edge(START, "agent")
graph.add_edge("agent", END)

# 1. Initialize AgentCore checkpointer, if memory_config is set in agent.yaml
memory_id = os.environ.get("BEDROCK_AGENTCORE_MEMORY_ID")
checkpointer = (
    AgentCoreMemorySaver(memory_id=memory_id, region_name=region) if memory_id else None
)

# 2. Compile graph with the checkpointer attached
agent_graph = graph.compile(checkpointer=checkpointer)

@app.get("/ping")
def ping():
    return {"status": "Healthy"}

@app.post("/invocations")
async def invoke(request: Request):
    payload = await request.json()
    user_message = payload.get("message", payload.get("prompt", ""))
    
    # 3. Extract session_id to maintain conversational thread state in AgentCore
    session_id = payload.get("session_id", "default-session")
    actor_id = payload.get("actor_id", "default-actor")
    config = {
        "configurable": {
            "thread_id": session_id,
            "actor_id": actor_id
        }
    }
    
    # Pass config to the graph invocation
    result = agent_graph.invoke({"message": user_message}, config=config)
    return result

if __name__ == "__main__":
    uvicorn.run(app, host="0.0.0.0", port=8080)
