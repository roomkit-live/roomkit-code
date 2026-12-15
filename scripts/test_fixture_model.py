"""Check what the shared model sends over the loopback HTTP connection."""
import json
import unittest
from urllib.request import ProxyHandler, build_opener

from fixture_model import LengthLimited, Model, call


class ModelTests(unittest.TestCase):
    def setUp(self):
        self.model = Model(
            [call("read", text="Checking", path="note", _thought="Plan"), LengthLimited("part")],
            models=["local", {"id": "other", "max_model_len": 64}],
            usage={"total_tokens": 7},
        )
        self.addCleanup(self.model.close)
        self.client = build_opener(ProxyHandler({}))

    def send(self, **request):
        with self.client.open(self.model.url + "/chat/completions",
                              data=json.dumps(request).encode(), timeout=5) as response:
            lines = [line.strip() for line in response if line.strip()]
        self.assertEqual(lines.pop(), b"data: [DONE]")
        return [json.loads(line.removeprefix(b"data: ")) for line in lines]

    def test_models_and_ordered_tool_stream(self):
        with self.client.open(self.model.url + "/models", timeout=5) as response:
            self.assertEqual(json.load(response)["data"],
                             [{"id": "local"}, {"id": "other", "max_model_len": 64}])
        chunks = self.send(messages=[{"role": "user", "content": "check it"}],
                           tools=[{"function": {"name": "read"}}])
        self.assertTrue(self.model.said("check it"))
        self.assertEqual(self.model.tools(), {"read"})
        self.assertEqual(chunks.pop()["usage"], {"total_tokens": 7})
        choices = [chunk["choices"][0] for chunk in chunks]
        self.assertEqual(choices[0]["delta"], {"reasoning_content": "Plan"})
        self.assertEqual(choices[1]["delta"], {"content": "Checking"})
        tool = choices[2]["delta"]["tool_calls"][0]["function"]
        self.assertEqual(tool["name"], "read")
        self.assertEqual(json.loads(tool["arguments"]), {"path": "note", "_roomkit_intent": "I call read"})
        self.assertEqual(choices[3]["finish_reason"], "tool_calls")

    def test_tool_results_and_repeated_last_reply(self):
        self.send(messages=[])
        result = {"role": "tool", "content": "ok"}
        for messages in [[result], []]:
            chunks = self.send(messages=messages)
            self.assertEqual(chunks[0]["choices"][0]["delta"], {"content": "part"})
            self.assertEqual(chunks[1]["choices"][0]["finish_reason"], "length")
        self.assertEqual(self.model.tool_results(), [result])
