FROM python:3.11-slim

WORKDIR /app

COPY agent.py .
COPY requirements.txt .
RUN --mount=type=cache,target=/root/.cache/pip \
    pip install -r requirements.txt

EXPOSE 8000

CMD ["python", "agent.py"]
