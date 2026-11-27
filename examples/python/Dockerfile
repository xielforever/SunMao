FROM python:3.12-alpine
WORKDIR /app
COPY requirements.txt app.py ./
RUN pip install --no-cache-dir --disable-pip-version-check -r requirements.txt
EXPOSE 8080
CMD ["python", "app.py"]
