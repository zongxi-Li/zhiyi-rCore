# Agent File System

第二阶段详见[共享查询计划、修订缓存与目录容量实验](AGENT_COLLABORATION_V2.md)。

持续查询使用与 QUERY_FILE 相同的过滤编码。新增 4501–4504 支持域内成员位图、差量、等待和溢出恢复。详见[协作内核 ABI 与验证边界](AGENT_COLLABORATION_RUNTIME.md)。

Easy-FS 仍是根目录文件系统。传统 `open`、`exec` 和 `agent_create` 均禁止访问保留前缀 `af.`。Agent 文件工具通过独立检查访问此空间。物理文件以目录项绑定到 inode，目录 `af.@catalog` 实际是普通 Easy-FS 元数据文件。公共命名空间的读写方式沿用原 ABI，没有多级目录。

## 数据和恢复

目录记录以 512 字节为槽，槽 0 包含 `AGFSv1` 和启动代次，后续槽是文件 ID。记录含校验和；原 Easy-FS 超级块与 inode 格式未修改。文件 ID/槽从 1 开始，最多 1024 个，逻辑删除写墓碑再截断数据、撤除授权，物理 inode 和 ID 不回收。每个文件 64 KiB，单次读写至多 2048 字节。磁盘镜像是可信输入。目录校验失败关闭 Agent 文件操作；格式没有通用断电事务或日志回滚。

所有者为内核绑定的 `(启动代次, Domain ID)`。下一次启动不会继承数字相同的旧 Domain 权限。旧所有者可在 Guest 内用 `fs_recovery_key` 设置 32 字节随机恢复密钥（全零撤销），在另一启动中用 `fs_recover` 将指定旧文件绑定到当前 Domain；成功清除该密钥。密钥不出现在查询、Context 指纹或 Bridge。密钥保存在受保护目录内，能直接读取磁盘镜像的宿主属于可信边界。

## 属性和查询

字段 ID 1–8 依次是 type、owner、tags、priority、created、modified、keyword、name。type 为 24 字节以内的词，tags 为逗号分隔的最多四个词（总长 64），priority 为 8 字节，owner 为 16 字节，时间为单调毫秒。owner、创建和修改时刻由内核生成或维护，普通属性操作不能伪造。content version 在写入或截断尝试时保守递增。写之前先持久化摘要失效，随后读取内容的前 72 字节更新；启动时重建遗留的失效摘要。关键词在这段摘要做忽略 ASCII 大小写的子串匹配，无全文索引或语义搜索。

按 type、owner、tag 维护有界排序 postings（最多 6144 项）；挂载时读目录并按 key/id 排序重建。查询选最短候选列表，对其他索引列表二分求交，再做非索引谓词。对候选数 C、条件数 K、posting 长度 P，查询上界为 O(C × K × log P)，写属性有 O(P) 的向量移动。Easy-FS 目录查找仍是线性。跨 Domain 需针对精确文件的 FILE_READ、FILE_WRITE、FILE_QUERY、FILE_ATTR 权限。Grant 绑定进程实例和 Domain 代次。

查询输入为 `after:u64, limit:u64, filters:bytes`，limit 为 1–8，最多 8 个 AND 条件。每个条件为 `field:u8, op:u8, len:u16, value`：0 等值（keyword 为子串，tags 为单词），1 存在（空值）。结果是 `next:u64,count:u64` 加 256 字节的记录数组，next=0 表示终止。ID、所有者、内容版本、创建时刻、修改时刻、尺寸、inode ID 分别在偏移 0、8、24、32、40、48、52；偏移 56 是 active/indexed/priority 标记，57–60 是名称/类型/标签/摘要长度。priority、name、type、tags、摘要分别从 64、72、96、120、184 开始。页之间没有快照隔离。
