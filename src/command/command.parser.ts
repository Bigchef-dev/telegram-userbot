import { Injectable } from '@nestjs/common';

export type CommandName = 'rappel' | 'sondage' | 'uncible' | 'group' | 'help';
export interface ParsedCommand {
  name: CommandName;
  args: string[];
  /** Arguments bruts, retours à la ligne et espaces internes préservés. */
  rawArgs: string;
}

@Injectable()
export class CommandParser {
  parse(input: string): ParsedCommand | null {
    const match = input.trim().match(/^\.([a-z]+)(?:\s+([\s\S]+))?$/i);
    if (!match || !['rappel', 'sondage', 'uncible', 'group', 'help'].includes(match[1].toLowerCase())) return null;

    const rawArgs = match[2]?.trim() ?? '';
    return {
      name: match[1].toLowerCase() as CommandName,
      args: rawArgs ? rawArgs.split(/\s+/) : [],
      rawArgs,
    };
  }
}
