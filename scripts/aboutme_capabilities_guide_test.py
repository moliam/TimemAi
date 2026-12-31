"""Offline contract for the embedded conversational Skill/MCP instructions."""
import json
import re
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
ENTRY = ROOT / 'resources/capabilities/skills/timem-aboutme/SKILL.md'
GUIDE = ENTRY.read_text(encoding='utf-8')


class AboutMeCapabilities(unittest.TestCase):
    def test_index_and_scope(self):
        self.assertLess(len(GUIDE.encode()), 16 * 1024)
        description = GUIDE.split('description: ', 1)[1].splitlines()[0][:160]
        for word in ('MCP', 'Skill'):
            self.assertIn(word, description)
        for name in ('普通 Skill', 'MCP 服务'):
            self.assertIn('「' + name + '」', GUIDE.split('## 可修改的范围')[0])
            self.assertIn('## ' + name + '\n', GUIDE)
        for stale in ('从下一 Turn 起生效', 'MCP 开关请用户使用面板'):
            self.assertNotIn(stale, GUIDE)

    def test_separate_selection_from_availability(self):
        skill = GUIDE.split('## 普通 Skill\n')[1].split('\n## ')[0]
        mcp = GUIDE.split('## MCP 服务\n')[1].split('\n## ')[0]
        for text in (skill, mcp):
            for term in ('当前 Agent', '无需配置确认', '本轮', '下一次模型请求'):
                self.assertIn(term, text)
        for term in ('self skills', 'self skill toggle <id> <on|off>', 'readfile', 'SKILL.md', '内置',
                     'next_request', 'saved_not_loaded'):
            self.assertIn(term, skill)
        for term in ('self mcp toggle <id> <on|off>', 'self mcp add', '不改系统默认', '工具', '拒绝',
                     'saved_not_ready', 'staged_for_next_request', 'SSE', '绝对路径', '继承的环境', '凭据', '不自动重试'):
            self.assertIn(term, mcp)
        self.assertRegex(mcp, r'"\$TIMEM_CLI" self mcp add')
        examples = [json.loads(line) for line in re.findall(r'^\{"id":.*$', mcp, re.M)]
        self.assertEqual({e['transport']['type'] for e in examples}, {'stdio', 'streamable_http'})
        for example in examples:
            self.assertEqual(set(example), {'id', 'name', 'transport'})
            transport = example['transport']
            if transport['type'] == 'stdio':
                self.assertEqual(set(transport), {'type', 'command', 'args'})
                self.assertTrue(transport['command'].startswith('/'))
                self.assertIsInstance(transport['args'], list)
            else:
                self.assertEqual(set(transport), {'type', 'url'})
                self.assertRegex(transport['url'], r'^https://[a-z.]+\.example/mcp$')


if __name__ == '__main__':
    unittest.main()
