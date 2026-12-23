#ifndef USAGE_CORE_H
#define USAGE_CORE_H

/* 用量统计核心库（移植自 cc-switch，MIT）的 C 接口。
 * 所有函数都可在任意线程调用，会阻塞到完成为止。返回的字符串须用 usage_core_free 释放。
 * 返回值统一为 JSON：成功 {"ok": <值>}，失败 {"error": "<说明>"}。 */

/* 打开（必要时创建）数据库。options：{"dbPath": "<绝对路径>"} */
char *usage_core_open(const char *options_json);

/* 执行一条命令。命令名与参数同 cc-switch 的 Tauri 命令，参数为 camelCase 的 JSON 对象。 */
char *usage_core_call(const char *command, const char *args_json);

/* 错误信息的语言："en" 为英文，其余为中文（默认）。只影响之后产生的错误。 */
void usage_core_set_language(const char *language);

/* 由应用提供的进程信息，只涉及当前用户的进程。request 为 JSON，返回以 malloc 分配的 JSON，由核心库释放；无法得知时返回 NULL。
 *   {"ask":"processes"}                              → [{"pid":1,"parent":0,"name":"node","started":<毫秒>}]
 *   {"ask":"arguments","pid":1}                      → ["node","/usr/local/bin/gemini"]
 *   {"ask":"environment","pid":1,"names":["A"]}      → {"A":"值"}，只含有值的
 *   {"ask":"folder","pid":1}                         → "/当前文件夹"
 *   {"ask":"writable","pid":1}                       → ["/以可写方式打开着的文件"] */
typedef char *(*usage_core_host)(const char *request);

/* 除 Claude Code、Codex 与 Antigravity 以外各工具打开着的会话，见 core/src/live。不需要先打开数据库。
 * args：{"off": ["已关闭的工具"]}；返回会话的列表。同一时间只执行一次。 */
char *usage_core_live(const char *args_json, usage_core_host host);

/* 上述工具中在本机有数据的，["opencode", …] */
char *usage_core_live_found(void);

void usage_core_free(char *text);

#endif
