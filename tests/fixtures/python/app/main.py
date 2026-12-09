from fastapi import FastAPI

app: FastAPI = FastAPI(title="demo")


@app.get("/")
def index():
    return {"ok": True}


if __name__ == "__main__":
    import uvicorn

    uvicorn.run(app, port=9000)
