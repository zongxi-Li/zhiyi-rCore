# 知弈 rCore E7–E12 复现说明

请先看 [报告](report.md) 和 [三组对照及补测](e12-summary.csv)。固定团队和动态团队在这批输入上均通过 30/30。动态组在健康输入下省去一次核验，但每次都要调用模型规划。已知流程可优先使用固定计划，目标需要运行时解析时再使用动态组队。实验没有证明动态方案有速度优势。

## 离线复核

在压缩包解压根目录运行以下命令，使用 Python 3.11 或更高版本，无需联网。校验脚本核对 21 份原始输入、配对关系和执行回执，再生成 Markdown、SVG 和 CSV。保留 inputs.sha256 可检测输入变化。试跑、服务日志和本机凭据均未打包。

~~~powershell
python ops/scripts/qa/rcore_eval_report.py output/rcore-E7-12
~~~

## 重新采集

须另备完整的 kinlin_ai 开发环境、Docker Desktop 和本机配置的 DeepSeek 凭据。宿主基线 683434da250ff2d5f1ee02392ce3c0bf231abeb6，rCore 工作树基线 ef6ab1481b40e95426edfb04579c8c3eba0c63ff，含未提交的实验改动。镜像以 images.txt 中记录的本机 ID 为准，Docker 镜像不在包内。E7、E7pool、E12 和 noexample 会产生真实 API 用量。请在新工作副本里放入包内脚本，输出目录须为空，保留旧数据供对照。

~~~powershell
$p='output/rcore-E7-12'
foreach($case in 'e7','e7pool','e9','faults','e11','stress','e12','noexample'){
    python ops/scripts/qa/rcore_eval.py $case
    if($LASTEXITCODE){throw $case}
}
python ops/scripts/qa/rcore_mission_trial.py --blocks 6 --output "$p/e8.csv"
$env:ZHIYI_P1417_QEMU_TEST='1'
python -m pytest apps/agent/tests/test_chat_guest_team.py -k "mission or delegation" -v --tb=short --junitxml="$p/mission.xml"
foreach($v in (3..13)+17){[Environment]::SetEnvironmentVariable("ZHIYI_P14${v}_QEMU_TEST","1","Process")}
python -m pytest apps/agent/tests/test_chat_guest_team.py -k "admission_rechecks or triage_admission or resource_aware or same_type_wrong or two_rounds_stop or resume_under or denial_and_plan or partial_tool_scope or invalid_registry or extension_invalid or extension_disk" -v --tb=short --junitxml="$p/govern.xml"
~~~

E10 另在 WSL 的 rCore 源码根目录执行。将包内 e10/isolate.sh 放在 docs/experiments/p15/，将 e10/check 放在 os/target/replay/ 下。核对 e10/image.sha256 的两个摘要后执行以下命令。需要本机 zhiyi-rcore-dev:consolidated 和源码中的启动固件与 acg/run.py。

~~~bash
bash docs/experiments/p15/isolate.sh os/target/replay
~~~

将脚本输出目录中的 0 至 9 号子目录复制到新的 output/rcore-E7-12/e10/，再运行离线复核。报告脚本针对本次完整样本，检查未通过时须先复查原始数据。新的服务时段可能产生不同错误和耗时，报告中的具体失败案例与结论需重新审阅。
