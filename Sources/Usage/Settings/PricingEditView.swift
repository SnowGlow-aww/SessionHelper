import SwiftUI

// 移植自 cc-switch（MIT）的 src/components/usage/PricingEditModal.tsx

/// 新增或编辑一条价格。
struct PricingEditView: View {
    @ObservedObject var model: PricingModel
    let isNew: Bool
    @State private var draft: ModelPricing
    @State private var problem: String?
    @State private var saving = false
    @State private var picking = false
    @State private var confirmingDiscard = false
    @Environment(\.dismiss) private var dismiss
    @Environment(\.tones) private var tones
    private let original: ModelPricing

    init(model: PricingModel, pricing: ModelPricing, isNew: Bool, problem: String? = nil) {
        self.model = model
        self.isNew = isNew
        original = pricing
        _draft = State(initialValue: pricing)
        _problem = State(initialValue: problem)
    }

    static func blank(_ modelID: String = "") -> ModelPricing {
        ModelPricing(modelId: modelID, displayName: "", inputCostPerMillion: "0", outputCostPerMillion: "0", cacheReadCostPerMillion: "0", cacheCreationCostPerMillion: "0")
    }

    var body: some View {
        VStack(spacing: 0) {
            Text(isNew ? L("新增定价") : L("编辑定价")).font(Layout.font(14, .semibold)).frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 24).padding(.top, 18)
            ThemedForm {
                Section {
                    if isNew {
                        field(L("模型 ID"), $draft.modelId, prompt: L("例如：claude-opus-5-6"))
                    } else {
                        LabeledContent(L("模型 ID")) { Text(draft.modelId).textSelection(.enabled).lineLimit(2).truncationMode(.middle) }
                    }
                    field(L("显示名称"), $draft.displayName, prompt: L("例如：Claude Opus 5.6"))
                } footer: {
                    if isNew {
                        VStack(alignment: .leading, spacing: 6) {
                            if overwrites { SettingCaption(L("该模型 ID 已有定价，保存后将覆盖原有价格。")) }
                            if let source = model.catalog?.config.catalog {
                                Button(L("从 \(source.rawValue) 导入…")) { picking = true }
                                    .help(L("无需手动填写，可从 \(source.rawValue) 选择模型定价"))
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                Section {
                    price(L("输入成本"), $draft.inputCostPerMillion)
                    price(L("输出成本"), $draft.outputCostPerMillion)
                    price(L("缓存读取成本"), $draft.cacheReadCostPerMillion)
                    price(L("缓存写入成本"), $draft.cacheCreationCostPerMillion)
                } header: {
                    Text(L("单价（美元 / 每百万 Token）"))
                }
            }
            .scrollBounceBehavior(.basedOnSize)
            Rule()
            HStack {
                if let problem { NoticeText(notice: .failure(problem)) }
                Spacer()
                Button(L("取消"), role: .cancel) { if draft == original { dismiss() } else { confirmingDiscard = true } }
                    .keyboardShortcut(.cancelAction)
                BusyButton(isNew ? L("添加") : L("保存"), busy: saving) { Task { await save() } }.keyboardShortcut(.defaultAction).buttonStyle(PrimaryButtonStyle())
            }
            .padding(.horizontal, 24).padding(.vertical, 12)
        }
        .frame(width: Layout.size(460), height: Layout.size(isNew ? 450 : 410))
        .background(tones.ground)
        .onChange(of: draft) { problem = nil }
        .interactiveDismissDisabled(draft != original)
        .alert(L("有未保存的修改"), isPresented: $confirmingDiscard) {
            Button(L("放弃修改"), role: .destructive) { dismiss() }
            Button(L("继续编辑"), role: .cancel) {}
        } message: {
            Text(L("关闭后，当前的修改不会保存。"))
        }
        .sheet(isPresented: $picking) {
            if let source = model.catalog?.config.catalog {
                CatalogImportView(model: model, source: source) { dismiss() }
            }
        }
    }

    private var overwrites: Bool {
        let id = draft.modelId.trimmingCharacters(in: .whitespaces)
        return model.rows.contains { $0.modelId == id }
    }

    private func field(_ title: String, _ value: Binding<String>, prompt: String) -> some View {
        LabeledContent(title) { TextField(title, text: value, prompt: Text(prompt)).labelsHidden().frame(width: Layout.size(230)) }
    }

    private func price(_ title: String, _ value: Binding<String>) -> some View {
        LabeledContent(title) { TextField(title, text: value).labelsHidden().multilineTextAlignment(.trailing).monospacedDigit().frame(width: Layout.size(120)) }
    }

    private func save() async {
        if let found = PricingRules.problem(draft) { return problem = found }
        saving = true
        defer { saving = false }
        do {
            try await model.save(draft, isNew: isNew)
            dismiss()
        } catch {
            problem = error.localizedDescription
        }
    }
}
