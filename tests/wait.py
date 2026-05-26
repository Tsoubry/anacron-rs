import os
import time

print("Start Python job!")

# env vars working?
test_var = os.getenv("TEST_VAR")
if test_var:
    print(f"Env var value: {test_var}")

time.sleep(60)

print("Python job finished!")
