FROM python:3.11-slim

WORKDIR /app

# The [hosting] extra requires pip >= 26
RUN pip install --no-cache-dir -U pip

COPY requirements.txt .
RUN pip install --no-cache-dir -r requirements.txt

COPY agent.py .

EXPOSE 8088
CMD ["python", "agent.py"]
