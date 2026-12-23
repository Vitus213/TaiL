## Why
用卡回执挤占剩余卡数，详情页可能继续展示重置前的额度。
## What Changes
打开详情、点击 Codex 环和用卡后主动查询 Codex，成功提示短暂独立显示，失败标记缓存。
## Capabilities
### New Capabilities
- `codex-details`: Codex 详情刷新和卡片状态展示。
### Modified Capabilities
无。
## Impact
TaiL CLI、Magpie 只读查询、Noctalia 桌面插件。保持用卡确认和防重复提交逻辑。
