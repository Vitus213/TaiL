#!/usr/bin/env bash
# Exercise actual panel callbacks with synthetic snapshots. Never invoke Magpie.
set -eu
plugin=${1:-$HOME/nix-config/home/linux/gui/base/noctalia/plugins/desktop}
script=$(mktemp --suffix=.luau)
trap 'rm -f "$script"' EXIT
{
cat <<'LUA'
local now, watches, commands, labels, buttons = 100000, {}, {}, {}, {}
local w = {group='codex',window='weekly',id='codex/weekly',remaining_fraction=0,
    codex={reset_card_count=1,reset_target='old',reset_card_expiries={500}}}
local data = {magpie={windows={w}}}
local state = {snapshot=data, completedAt=1}
local function publish(k,v)
    if k=='tail.quota' then state=v elseif watches[k] then watches[k](v) end
end
local noctalia = {pluginDataDir=function() return '.' end, nowMs=function() return now end,
    formatTime=function() return 'date' end, setUpdateInterval=function() end,
    state={get=function() return state end,watch=function(k,f) watches[k]=f end,set=publish},
    json={decode=function(v) return v end},runAsync=function(cmd,cb)
        table.insert(commands,{args=cmd,finish=cb}); return true end}
local function node(props)
    if type(props)=='string' then labels[props]=true
    elseif type(props)=='table' then
        if props.key then buttons[props.key]=props end
        if props.text then labels[props.text]=true end
    end
    return props
end
local ui=setmetatable({runtimeDir=noctalia.pluginDataDir,command=function(...) return {...} end},
    {__index=function() return node end})
local function require() return ui end
do
LUA
cat "$plugin/tail-quota-sync.luau"
echo end
sed '/^return quota$/d' "$plugin/tail-quota.luau"
cat <<'LUA'
local function render() labels={}; quota.view(function() end,render) end
local function finish(i) now+=1; commands[i].finish({exitCode=0,stdout=data}) end
local function forced(i) assert(commands[i] and table.find(commands[i].args,'--refresh-codex'),'missing forced read '..i) end
-- Let the offline snapshot arrive while the initial live query is pending.
local cached=table.remove(commands,1)
assert(table.find(cached.args,'--cached'))
cached.finish({exitCode=0,stdout=data})
render(); buttons['codex-'..w.id].onRightClick(); finish(1); forced(2); finish(2)
render(); assert(labels['1 张'] and labels['卡片到期'])
assert(not labels['额外额度'])
w.codex.credits=true; render(); assert(labels['可使用 Credits'] and labels['剩余 0.00%'])
w.remaining_fraction=0.01; render(); assert(not labels['额外额度'])
w.remaining_fraction=0; w.codex.credits=false; render(); assert(not labels['额外额度'])
publish('tail.useReset',{target='old',id=w.id,revision=state.completedAt})
assert(table.find(commands[3].args,'--confirm')); finish(3); forced(4)
w.codex={reset_card_count=0}; w.remaining_fraction=1; finish(4); render()
assert(labels['0 张'] and not labels['卡片到期'] and labels['已重置'])
now+=4000; update(); render(); assert(not labels['已重置'])
w.codex={}; render(); assert(labels['—'] and not labels['卡片到期'])
quota.closeDetails(); render(); buttons['codex-'..w.id].onRightClick(); forced(5)
commands[5].finish({exitCode=1}); render(); assert(labels['缓存 · 剩余 100.00%'])
quota.closeDetails(); render(); buttons['codex-'..w.id].onClick(); forced(6)
assert(#commands==6); print('Codex details OK')
LUA
} > "$script"
luau "$script"
