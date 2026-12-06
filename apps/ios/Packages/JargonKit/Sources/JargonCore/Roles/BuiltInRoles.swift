import Foundation

/// The seventeen desktop role presets (`apps/desktop/src/roles.ts` BUILT_IN_ROLES). Ids equal the desktop
/// `Perspective` raw values. Each `systemPrompt` is exactly the desktop role brief
/// (`jargon-compose/src/roles.rs`, per-role const) and nothing else: the shared policy and role
/// preamble are added by the composer (`RolePrompt.systemText(for:)` builds that exact desktop text).
public enum BuiltInRoles {
    public static let all: [RolePreset] = [
        make("auto", "General prompt engineer", DesktopPromptText.general),
        make("software_engineer", "Software engineer", DesktopPromptText.softwareEngineer),
        make("founder", "Founder", DesktopPromptText.founder),
        make("web_designer", "Designer", DesktopPromptText.designer),
        make("marketer", "Marketer", DesktopPromptText.marketer),
        make("physician", "Physician / doctor", DesktopPromptText.physician),
        make("lawyer", "Lawyer", DesktopPromptText.lawyer),
        make("researcher", "Researcher / academic", DesktopPromptText.researcher),
        make("product_manager", "Product manager", DesktopPromptText.productManager),
        make("writer", "Writer", DesktopPromptText.writer),
        make("game_developer", "Game developer", DesktopPromptText.gameDeveloper),
        make("agentic_engineer", "AI / agentic engineer", DesktopPromptText.agenticEngineer),
        make("social_media_creator", "Social media & AI content creator", DesktopPromptText.socialMediaCreator),
        make("data_analyst", "Data analyst / scientist", DesktopPromptText.dataAnalyst),
        make("devops_engineer", "DevOps / SRE", DesktopPromptText.devopsEngineer),
        make("ai_visual_creator", "AI image & video creator", DesktopPromptText.aiVisualCreator),
        make("security_engineer", "Security engineer", DesktopPromptText.securityEngineer)
    ]

    public static let defaultID = "auto"

    public static func role(id: String) -> RolePreset? { all.first { $0.id == id } }

    private static func make(_ id: String, _ name: String, _ brief: String) -> RolePreset {
        RolePreset(id: id, name: name, systemPrompt: brief, isBuiltIn: true)
    }
}

/// Builds the exact desktop system text for a role.
public enum RolePrompt {
    /// POLICY + preamble + brief (desktop `system_text`, Prompt intent, non-compact).
    static func systemText(brief: String) -> String {
        "\(DesktopPromptText.policy)\n\n\(DesktopPromptText.preamble)\n\n\(brief)"
    }

    /// The full desktop system text for a role: POLICY, preamble, then the brief. A built-in role
    /// contributes its brief; a custom role's text is fenced with the desktop header so it cannot
    /// override the rules. Validate custom roles with `RoleRules.problem(for:)` before saving.
    public static func systemText(for role: RolePreset) -> String {
        if role.isBuiltIn { return systemText(brief: role.systemPrompt) }
        let brief =
            "\(DesktopPromptText.customHeader)\n<user_role_brief>\nRole: "
            + "\(role.name.trimmingCharacters(in: .whitespacesAndNewlines))\n"
            + "\(role.systemPrompt.trimmingCharacters(in: .whitespacesAndNewlines))\n</user_role_brief>"
        return systemText(brief: brief)
    }
}

/// Custom-role validation, ported from desktop `roleProblem` (roles.ts) and `CustomRole::is_valid`
/// (jargon-compose roles.rs). Lengths count Unicode scalars, as desktop counts `char`s.
public enum RoleRules {
    public static let idPrefix = "custom:"

    /// Why `name`/`prompt` cannot be saved, in the user's words, or nil.
    public static func problem(name: String, prompt: String) -> String? {
        let max = RolePreset.self
        if name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return "Give the role a name." }
        if name.unicodeScalars.count > max.nameLimit { return "Name is over \(max.nameLimit) characters." }
        if name.unicodeScalars.contains(where: { $0.properties.generalCategory == .control }) {
            return "Name cannot contain line breaks or tabs."
        }
        if name.contains("user_role_brief>") { return "Name cannot contain the text user_role_brief>." }
        if prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return "Write the role's instructions." }
        if prompt.unicodeScalars.count > max.promptLimit { return "Instructions are over \(max.promptLimit) characters." }
        if prompt.unicodeScalars.contains(where: {
            $0.properties.generalCategory == .control && $0 != "\n" && $0 != "\t"
        }) {
            return "Instructions contain a character that cannot be saved."
        }
        if prompt.contains("user_role_brief>") { return "Instructions cannot contain the text user_role_brief>." }
        return nil
    }

    /// Why a whole custom role (id included) cannot be saved, or nil.
    public static func problem(for role: RolePreset) -> String? {
        if role.isBuiltIn { return "Built-in roles cannot be saved as custom roles." }
        guard role.id.hasPrefix(idPrefix), role.id.count > idPrefix.count,
            !BuiltInRoles.all.contains(where: { $0.id == role.id })
        else {
            return "Custom role ids must look like custom:<id>."
        }
        return problem(name: role.name, prompt: role.systemPrompt)
    }
}
