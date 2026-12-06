-- P3-1（004）：时间窗值守声明表。纯声明面零行为耦合（不做自动静音，spec R1 最小语义）。
-- PK=(group_id,name)：一组成员一名一窗；窗行不随成员退群级联删（DECISIONS P3-1）。
CREATE TABLE windows(group_id TEXT NOT NULL REFERENCES groups(id), name TEXT NOT NULL, spec_json TEXT NOT NULL, updated_at INTEGER NOT NULL, PRIMARY KEY(group_id, name));
