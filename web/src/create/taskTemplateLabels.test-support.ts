const starterTitles: Readonly<Record<string, string>> = {
  'Research a topic': 'Research',
  'Analyze a spreadsheet': 'Analyze data',
  'Write a document': 'Write a doc',
  'Build a website': 'Build a site',
  'Write code': 'Code',
};

export function starterTitle(menuLabel: string) {
  const title = starterTitles[menuLabel];
  if (!title) throw new Error(`No starter title for ${menuLabel}`);
  return title;
}
